# Feature inventory and parity

There is one user interface today: the Tauri app (web frontend in `app/src`, shell in `app/src-tauri`), on Windows, macOS and Linux.
`docs/NATIVE-PHASE2.md` (Phase 2, in progress) replaced the Tauri plugins with native code in `crates/scribe-desktop` (logging, single instance, autostart, hotkeys, notifications, opener, updates), but every window, the tray and the pill are still Tauri.
Phase 3 adds a Slint shell for Windows (`docs/NATIVE-PHASE3.md`; `docs/CORE-SPLIT.md` for the engine and shell seams); it lives in `native/` and ships to nobody yet, with the pill, the tray and the main window's frame built on the real engine and every page still to come, beside the trial `spikes/slint-trial` (`RESULTS.md` there); beta versions (`docs/BETA.md`) are the Tauri app too, and Scribe Dev, also a Tauri build, was retired on 2026-12-07 (`docs/DEV_BUILDS.md`).
This file is the inventory the Slint shell must match, one row per user-facing feature or surface as the Tauri app has it today, and the record of where Windows, macOS and Linux differ.
Behavior in the shared core (`crates/scribe-core`, `crates/scribe-desktop`) reaches every shell automatically; a row whose "Where it lives" says "web UI only" must be rebuilt in Slint.
Until the Slint shell lands, a change must keep Windows, macOS and Linux behaving alike or record the difference here; from the day it lands, every user-facing change is made in both shells or recorded here as a gap, in the same pull request, by editing the row (or adding one).
Other documents cover parts of this and are not copied here: `docs/SETTINGS-MAP.md` (every setting and its effects), `docs/MICROPHONE-OFF.md` (microphone-off messages), `docs/install/*.md` (per-OS behavior), `README.md` "Where Scribe runs".

Columns: **Where it lives** is shared core (`scribe-core`), scribe-desktop, or web UI only (`app/src`, `app/src-tauri`).
**Windows, macOS, Linux today** says whether the three systems behave alike: Same, Differs (Notes says how), Missing (Notes says where), N/A (cannot apply, Notes says why), or Unverified (cannot tell from the code; Notes says what would settle it).
**Slint shell** is Not started, Spike only (`spikes/slint-trial` covers it with fixture data, not the engine), Built (in `native/` on the real engine, checked on a CI runner; Notes says what differs and what no person has checked yet), or Not needed (Windows only, so macOS and Linux items have no Slint equivalent).

| Feature | Where it lives | Windows, macOS, Linux today | Slint shell | Notes (files) |
| --- | --- | --- | --- | --- |
| Dictation pipeline (record, transcribe, filler, replacements, output, save) | shared core | Same | Not started | `scribe-core/src/dictation.rs`, `dictation_worker.rs`; flow in `SETTINGS-MAP.md`. |
| Speech engines, model catalog, download, delete | shared core | Differs | Not started | `model_manager.rs`, `whisper_server.rs`, `parakeet.rs`. Whisper cannot stay loaded on macOS and Linux (runs once per dictation), so "Keep the speech model loaded" means something different there. |
| Speech engine memory shown (Models page, Home, tray) and "Unload the model after" | shared core figures and tray line, page in web UI | Differs | Not started | `process_info.rs` measures, `speech_engine.rs` `memory_label` writes the tray line, `app/src/lib/engineStatus.ts` writes the page text (same words; Slint must copy both, including the commit sentence behind More). RAM, graphics card memory and commit are shown apart, never added up. Windows: RAM is the private working set (Task Manager's Memory column), card memory the dedicated GPU memory, commit Task Manager's Commit size. macOS shows only RAM (the physical footprint, which includes GPU memory there); Linux only RAM (anonymous resident memory). The unload choice (1, 5 or 15 minutes) appears only while "Keep the speech model loaded" is off. |
| GPU acceleration probe and card choice | shared core | Differs | Not started | `gpu.rs`: probe works on Windows only (bundled whisper binaries are Windows only); elsewhere "not probed". |
| Live transcription, split on pause | shared core | Same | Not started | `incremental.rs`. |
| Silence trim, auto-stop, minimum and hard-stop lengths | shared core | Same | Not started | `audio.rs`, `settings.rs`. |
| Custom words (Whisper prompt, budget) | shared core, limit copy in web UI | Same | Not started | `prompt_budget.rs`; the web UI repeats the limit in `app/src/lib/promptBudget.ts`, which Slint must also show. |
| Filler word removal | shared core | Same | Not started | `filler.rs`. |
| Replacements file (hot reload, skipped-line report) | shared core | Same | Not started | `replacements_file.rs`, `text_replace.rs`. |
| History database, retention, combine | shared core | Same | Not started | `db.rs`, `data_hygiene.rs`. |
| Speech check before typing (voice detector, silence words) and the kept "Nothing heard" recording with "Transcribe anyway" | shared core, actions in web UI | Same | Not started | `voice.rs`, `nothing_heard.rs`, `docs/VOICE-CHECK.md`; the bundled voice detector runs on all three systems. "Transcribe anyway" is a button on the "Nothing heard" toast and a row in History (`App.tsx`, `views/History.tsx`); the native window has no toasts, and its History page (`native/ui/pages/history.slint`) does not show the kept recording yet: a gap until it adds the row (the recording is still kept by the shared core, `scribe_core::nothing_heard::last` and `dictation::transcribe_nothing_heard` are there for it, and the Tauri window's History can transcribe it). The native shell finds the bundled detector beside its exe (`bin/windows/`, `models/`), checked by the native proofs job. Without the detector Scribe falls back to the loudness gate plus the classic silence-phrase check. Where the recording is kept follows History and "Save audio clips" in the shared core (`nothing_heard::Keeping`), so both shells behave the same: "Clear history" and "Clear notes" (both shells call the shared clean-up), the startup sweep (run in each shell's setup) and `Core::shutdown` remove it as `docs/VOICE-CHECK.md` says. Until the native History page has the row, the native shell keeps a saved recording (History and "Save audio clips" on) that it cannot offer to transcribe; it is cleared only by the next "Nothing heard" recording replacing it, the History retention window and "Clear history" (or by turning either setting off, which makes it last this run only). |
| Notes (hold toggle key, tap Q) and note retention | shared core | Differs | Not started | Chord is `cfg(windows)` in `scribe-core/src/hotkeys.rs`; install guides say macOS and Linux have no note chord. |
| File transcription | shared core | Same | Not started | `file_transcribe.rs`. |
| Export (Markdown, CSV, JSON) and import | shared core | Same | Not started | `export.rs`, `import.rs`. |
| GitHub backup, sign-in, restore | shared core | Unverified | Not started | `github_backup.rs`, `github_oauth.rs`, `note_sync.rs`; same code, but the sign-in opens the browser through the per-OS opener. Hands-on run on macOS and Linux would settle it (README calls those builds betas with little hands-on use). |
| Local AI: transform selection, note analysis | shared core | Differs | Not started | `selection_transform.rs`, `note_analysis.rs`; selection capture is per-OS (`can_capture_selection` in `platform/*`), so Wayland and macOS permission limits apply. |
| Start and stop sounds, error sound | shared core | Unverified | Not started | `sounds.rs` (cpal, no webview). Only Windows was hand-tried (owner heard it in Scribe Dev); a listen on macOS and Linux would settle it. |
| Microphone choice, fallback, record and play test | shared core, page in web UI | Same | Built (Stage 4, the Microphone page) | `audio.rs`, `test_audio.rs`, `views/Audio.tsx`. Slint: `native/src/pages/microphone*` on the real engine (`CoreMicrophone`); the test clip plays through the shell's clip player (History's), not the web view's audio element. See "Microphone, behavior by behavior" below. |
| Microphone-off detection, cue, notification | shared core | Differs | Not started | `mic_check.rs`, `docs/MICROPHONE-OFF.md`. Muted and privacy-switch reasons come from Windows code (`platform/windows/mic_state.rs`); only Missing, Silent and Lost can fire on macOS and Linux, and messages say "in Windows". The live mute-switch check (silence in the first 0.3 s, 1.5 s of zeros mid-recording) runs on Windows only: it learns each microphone by its endpoint id, and macOS and Linux keys are names or routing aliases (`alsa:default`, `alsa:pipewire`, `alsa:pulse`, `cpal:<index>:<name>`), so there they keep the check at the stop. On macOS the silent message points to the microphone permission instead of a mute switch. A lost microphone mid-recording (stream error, no audio) is handled the same everywhere. |
| Paste, type out, copy, clipboard restore | shared core | Differs | Not started | `output.rs`, `platform/{windows,macos,linux}.rs`. Windows: direct; macOS: needs Accessibility; Linux: XTEST on X11, RemoteDesktop portal on Wayland, else copy only. |
| Paste permission prompts | web UI only | Differs | Not needed | macOS Accessibility and Wayland portal grant (`commands/output.rs`, `OutputSettings.tsx`); Windows needs none. |
| Elevated-app paste block message | shared core | N/A | Not started | `output.rs`; Windows only concept. |
| External state, status file, CLI and MCP clients | shared core | Same | Not started | `state_server.rs`, `status_file.rs`, `docs/integrations/dictation-state-contract.md`. |
| Self-test and diagnostics text | shared core, button in web UI | Same | Not started | `self_test.rs`, `diagnostics.rs`, `components/CopyDiagnostics.tsx`. |
| Global hotkeys (register, press or release, conflicts) | scribe-desktop, rules in core | Differs | Not started (the shell supplies a host) | `scribe-desktop/src/hotkeys*.rs`, `scribe-core/src/hotkeys.rs`. Defaults differ per OS (README, install guides); Linux Wayland uses the GlobalShortcuts portal (`platform/linux/shortcuts.rs`). |
| Hold-to-talk Ctrl+Win, modifier-only hotkeys | shared core | N/A | Not started | `cfg(windows)` in `scribe-core/src/hotkeys.rs`; macOS and Linux guides say Windows only. |
| Wayland shortcuts panel (bind again, configure) | web UI only | N/A | Not needed | `commands/hotkeys.rs`, `components/WaylandShortcuts.tsx`; Linux only. |
| One running copy, `Scribe toggle`, remote commands | scribe-desktop, focus in web UI shell | Unverified | Not started | `scribe-desktop/src/instance/{windows,linux,socket}.rs`, `remote_command.rs`; focus on second launch is `process_second_launch` in `app/src-tauri/src/lib.rs`. macOS path (socket) has no hands-on record in the code; a second launch on a Mac would settle it. |
| Start at sign-in | scribe-desktop, rules in core, toggle in web UI | Differs | Not started | `scribe-desktop/src/autostart.rs`, `scribe-core/src/autostart.rs`. Windows Run key plus the Startup apps switch sync (tray refresh is `cfg!(windows)` in `tray.rs`); per-OS entries elsewhere. |
| Notifications (toasts) | scribe-desktop | Differs | Not started | `scribe-desktop/src/notify.rs`: Windows toast needs the installer's shortcut; macOS app sender; Linux D-Bus. |
| Open files and links | scribe-desktop | Unverified | Not started | `scribe-desktop/src/open.rs`; hands-on check on macOS and Linux would settle it. |
| Log file | scribe-desktop | Same | Not started | `scribe-desktop/src/logging.rs`. |
| Start-failure guard and safe mode | scribe-desktop | Unverified | Not started | `start.rs`, `session.rs`; the session-end handling is described for Windows (`docs/NATIVE-PHASE2.md`); behavior on macOS and Linux is not stated. |
| Update check, download, verify, install | shared core, panel in web UI | Differs | Not started | `scribe-core/src/updates.rs`: Windows installs in-app (plugin fallback in `update_fallback.rs`); MSI installs link to the release; macOS and Linux update by manual download. The Slint screens for it are built (last row of this group); what is still open is the shell side of an install, which hands the setup over on exit (`updates::launch_pending`) and is not part of Stage 5. |
| Beta versions ("Get beta versions" in General, Updates; the beta feed) | shared core, switch in web UI | Differs | Built | The switch and its two sentences are in the native Updates card (`native/ui/update/panel.slint`), shown only when the engine offers it (`UpdateSnapshot::beta_channel`); placed in General (Stage 4). `scribe-core/src/updates.rs` (`beta_channel_offered`, `choose`), `components/UpdatesPanel.tsx`, `docs/BETA.md`. Windows setup installs only: the beta release carries only the Windows setup, so MSI, macOS and Linux copies hide the switch and never read the beta feed. |
| Update screens: Updates card (General), full-window update screen, "What's new" line | web UI only | Differs | Built | `UpdatesPanel.tsx`, `UpdateOverlay.tsx`, `ReleaseNotes.tsx`; macOS and Linux show the manual-download wording. Native: `native/ui/update/`, `native/src/update_view.rs`; every state and theme has a golden picture, the keyboard path is tested, and `docs/NATIVE-PHASE3.md` "Stage 5 results" lists what differs: the notes show **bold**, `code` and links as today's do, laid out word by word (`ui/update/flow.slint`; links are buttons that open the address in the default browser, by mouse, Enter, Space or a screen reader, and a focused link is scrolled into the notes box's view; a link's address is its accessible description, with no hover tooltip drawn where today's button has a `title`), every word within 1 device pixel of today's at 100, 125 and 150 percent (`docs/NATIVE-PHASE3.md`, "Rich release notes") except two cases: a word wider than a whole line (drawn character by character, so a long `code` piece keeps its chip and a long bold piece its weight; past 256 characters it wraps as plain text) keeps its lines to itself, where today's goes on after it on its last line (accepted, not to be built), and its characters are shaped one by one, so kerning between them is lost (up to 2 device px of drift in Inter) and a long word in Arabic, Hebrew or an Indic script loses its joining and is laid out left to right, and Inter's contextual forms (an asterisk between digits is drawn wider in a line shaped whole) are not applied across words (Inter only: Segoe UI, the Windows font, has no such form); today's `code` in notes was a block of its own line (the global `code` rule), fixed in `release-notes.css` to sit in the line as both shells now show it; a heading is capitalized in Rust; "last checked" is in the 12-hour en-US form; the logo pulse and the sweep are linear loops. In the main window ("Update screens in the frame" in that document): the "What's new" line, the "Update v…" button and the full-window screen are shown on the real engine's state; the full-window screen keeps the keyboard inside it (Tab and Shift+Tab walk its stops, the notes box while it scrolls, each link in the notes and Continue, and go round at either end; Ctrl+K does not reach the search) where today's `aria-modal` screen lets Tab and Ctrl+K reach the page behind it; Escape does nothing and one Tab reaches Continue, as today. The button's `title` is its accessible description, with no tooltip drawn. Today's in-app toast for a new version ("Scribe … is available. Open General to install it.") has no native counterpart yet (the native window has no toasts). The card is placed in General (Stage 4), beside the App card. |
| Moving a Tauri install onto the Slint build | updater and installer | N/A | Not started | Windows only; proven only by a spike (`spikes/bundle-bridge/RESULTS.md`). |
| Main window: custom title bar, sidebar of 14 pages | web UI only | Differs | Built (Stage 3: the frame; every page an empty, titled placeholder until Stage 4) | `app/src/App.tsx`, `lib/navigation.ts`; Windows adds native title bar styling (`style_native_titlebar`, `cfg(windows)` in `lib.rs`). Slint `native/ui/frame/`, `native/src/window.rs`, `nav.rs` (checked against `navigation.ts` by a test). Slint differences: the window title is "Scribe" on a stable build where today's is empty ("Scribe Dev" on both Dev builds); the title bar's mark has no glow (`drop-shadow` on an image); the sidebar's entries are tab items to a screen reader where today's are buttons with "current page"; the sidebar and the dialog scrim are flat colors (approved: no backdrop blur); text is drawn unhinted, with a fraction-of-a-pixel stroke on regular-weight text to match today's weight. See `docs/NATIVE-PHASE3.md`, "Stage 3 results", for the measured look. |
| Settings search (sidebar, Ctrl+K) | web UI only | Same | Built (Stage 3) | `components/SettingsSearch.tsx`, `lib/settingsSearch.ts`; Slint `native/ui/frame/search.slint`, `native/src/settings_search.rs` (the index and ranking, checked against `settingsSearch.ts` by a test). Slint difference until Stage 4: a result opens its page and says the setting it went to, but cannot scroll to the setting or flash it, since the pages are empty. |
| Pop-up dialogs (confirm, danger, information) | web UI only | Same | Built (Stage 3: the frame's dialog host; pages use it from Stage 4) | `components/modal.tsx`; Slint `native/ui/frame/dialogs.slint`, `window.rs` (`MainWindow::ask`). Slint difference: Tab and Shift+Tab stay inside the dialog, where today's lets the focus walk out to the page behind the scrim. |
| Minimize to tray on close, saved window size | web UI only | Unverified | Built (Stage 3) | `lib.rs` (CloseRequested), `window_size.rs`; same code on all three, tray behavior on Linux desktops without a tray host is not checked. Slint `native/src/window.rs`, `placement.rs`. Slint difference: closing destroys the window (its memory goes back) where today's hides it; the native window remembers its place, size, maximized state and page itself while the shell runs, and opens in the middle of the main monitor when its place is on no monitor any more (today's stays where Windows left it). A new start opens at the Appearance size, centered, as today. |
| Home: status, setup strip, fix links | web UI only | Same | Not started | `views/Dashboard.tsx`, `components/SetupStrip.tsx`. |
| First run | web UI only | Same | Not started | No wizard; Home prompts "Download a model" (`SETTINGS-MAP.md`). |
| History page (tabs, search, date filter, sort, expand, combine, row actions, clip playback) | web UI only | Same | Built (Stage 4, the pathfinder) | `views/pages.tsx` (`HistoryPage`), `views/History.tsx`, `components/transcript.tsx`, `views/history.css`; Slint `native/ui/pages/history.slint`, `native/src/pages/history*` on the real engine (`CoreHistory`), proven on the fixture engine (`docs/NATIVE-PHASE3.md`, "Stage 4, History"; every behavior and how it compares is in "History, behavior by behavior" below). Today's page has no in-app editor (editing is "Open in external editor") and no date grouping. Slint differences: "Sync to GitHub" on the Notes tab is left out until the shell's GitHub credential is its own (`native/README.md`, "Known gaps"); clips play through the shell's own player on the engine's sound library (the engine plays only its cues); the date fields take the arrow keys, Delete and the calendar, not typed digits; the combine preview keeps the keyboard inside it; dates are always the en-US form. |
| Transcribe a file page | web UI only | Same | Not started | `views/Transcribe.tsx`. |
| Dictation page (after you dictate, floating pill) | web UI only | Differs | Built (Stage 4, one pass) | `views/pages.tsx` (`DictationPage`), `components/OutputSettings.tsx` (`OutputSettingRows`), `views/Settings.tsx` (`PillSettings`); the recording, silence and live transcription settings are on the Microphone page and GPU acceleration on Models and language (`views/Audio.tsx`, `MicrophoneView` and `GpuSettings`). Differs: the clipboard-history sentence per OS, and the paste permission rows on macOS and Wayland (row above, not needed in Slint). Slint `native/ui/pages/dictation_page.slint`, `native/src/pages/dictation_page*` on the real engine (`CoreDictation`, today's `patch_settings`), named `dictation_page` because `native/scripts/dictation.ps1` is Stage 2's real dictation. Proven headless and on a Windows runner (`native/scripts/dictation_page.ps1`: every proof check passed, and all 50 boxes of four states within one device pixel of today's at 100%, 125% and 150%, the worst 0.09 px at 100%, and 1.00 px at 125% and at 150%, the Pill style field's left edge; the pull request's last report gives each scale's worst box); the words under each setting are checked headless only, since the proof's UI Automation client cannot read a description. Every behavior and how it compares is in "Dictation, behavior by behavior" below. |
| Words page (custom words, replacements, filler) | web UI only | Same | Not started | `CustomWords.tsx`, `Replacements.tsx`, `views/Settings.tsx`. |
| Microphone page | web UI only | Same | Built (Stage 4, one pass) | `views/pages.tsx` (`MicrophonePage`), `views/Audio.tsx` (`MicrophoneView`: the Input card and the Recording card with Advanced timing); Slint `native/ui/pages/microphone.slint`, `native/src/pages/microphone*` on the real engine (`CoreMicrophone`: today's `patch_settings`, `list_microphones`, `record_test_clip`, `get_test_clip_audio`), proven on the fixture engine. Every behavior and how it compares is in "Microphone, behavior by behavior" below. |
| Models and language page | web UI only | Differs | Not started | `views/Models.tsx`; keep-loaded wording differs on macOS and Linux. |
| Hotkeys page | web UI only | Differs | Not started | `views/Hotkeys.tsx`, plus the Wayland panel row above. |
| Local AI page | web UI only | Same | Not started | `views/Settings.tsx`, `TransformSelectionPanel.tsx`. |
| GitHub backup and export page | web UI only | Same | Not started | `views/Sync.tsx`. |
| Your data page (retention, clips, logs, clear history) | web UI only | Same | Built (Stage 4, one pass) | `views/pages.tsx` (`YourDataPage`), `views/DataPrivacy.tsx`, `views/Sync.tsx` (`part="files"`: export and restore); Slint `native/ui/pages/your_data.slint`, `native/src/pages/your_data*` on the real engine (`CoreYourData`, the bodies of today's data commands), proven on the fixture engine. Every behavior and how it compares is in "Your data, behavior by behavior" below. |
| Appearance (themes, custom colors, pill colors, window size) | web UI only | Same | Built (Stage 4, one pass) | `views/pages.tsx` (`AppearancePage`), `views/Themes.tsx`, `lib/customTheme.ts`, `views/Settings.tsx` (`PillColorSettings`), `views/DataPrivacy.tsx` (`WindowSizeSettings`); Slint `native/ui/pages/appearance.slint`, `native/src/pages/appearance*` on the real engine (`CoreAppearance`: today's `patch_settings` and `save_window_size`). A theme picked repaints the whole window through the engine's settings event, as today. Slint differences: the color inputs are the kit's `ColorField` (approved: the swatch in today's box, a palette and the hex code to type in it); the custom colors' code is on one line where today's chip wraps it onto three. Every behavior and how it compares is in "Appearance, behavior by behavior" below. |
| General settings (startup, tray, notifications, sounds, Open Scribe hides) | web UI only | Same | Built (Stage 4, one pass) | `views/pages.tsx` (`GeneralPage`), `views/Settings.tsx` (`AppBehaviorSettings`); Slint `native/ui/pages/general.slint`, `native/src/pages/general*` on the real engine (`CoreGeneral`, today's `patch_settings`), with the Updates card of Stage 5 placed beside it. Proven headless and on a Windows runner by keyboard and mouse (`native/scripts/general.ps1`), and every box within one device pixel of today's window at 100, 125 and 150 percent; every behavior and how it compares is in "General, behavior by behavior" below. |
| About, release history | web UI only | Same | Not started | `views/About.tsx`, `ReleaseNotes.tsx`. |
| Developer page | web UI only | Same | Not started | `views/Developer.tsx`; opt-in. |
| Floating pill (dot, bar, text; states; drag; colors; takes no focus) | web UI only | Differs | Built (Stage 2: all 13 states on engine events, real dictation on a runner) | `app/src/PillApp.tsx`, `pill.css`; Slint `native/ui/pill.slint`, `native/src/pill.rs`, `pill_window.rs`. `docs/install/linux.md` says the see-through background may draw solid on Linux. Slint differences: no hover tooltip (the words are its accessible description); the position is saved after a drag only, where Tauri also saves its own grow-upward moves; a failed engine copy is only logged (Tauri falls back to the web clipboard). Not checked by a person: transparency over a real desktop, a drag between monitors with different scales, Narrator (`docs/NATIVE-PHASE3.md`, "Stage 2 results"). |
| Tray icon and menu (Start, Stop, Paste, Open Scribe, History, Settings, Launch at startup, Quit) | web UI only (Tauri shell) | Unverified | Built (Stage 2: icon, tooltip, the 8 items on the engine) | `app/src-tauri/src/tray.rs`; Slint `native/src/tray.rs`, `tray_menu.rs`. macOS and Linux tray appearance and menu behavior have no recorded check. Slint differences until the switch: ticking "Launch at startup" is refused and the tick goes back (the sign-in entry is never written), and the tick is not re-read from Windows' Startup apps switch on hover. Open History and Settings open the main window on History and Dictation, as today (the pages are empty until Stage 4). While its menu is open the Slint pill cannot appear (the menu's loop holds the UI thread); today's app is unchecked for the same. Not checked by a person: the icon in a real taskbar, the tooltip on hover, a left click (`docs/NATIVE-PHASE3.md`, "Stage 2 results"). |
| Platform wording in copy | web UI only | Differs | Not needed | `app/src/lib/platform.ts` (`forPlatform`); Slint is Windows only. |
| Error messages shown to the user | shared core text, web UI copy | Unverified | Not started | Core codes and messages (`error.rs`, `MicOff`) plus frontend strings. Every frontend-written error, warning, blocked-reason and empty-state string is now listed per page in `docs/WEBVIEW-MESSAGES.md`, with whether `native/` already says it. The native pages show the engine's message or code only, without the web view's 21 friendly code texts (`backend.ts`). |
| Accessibility: screen reader, input methods | web UI only | Unverified | Spike only (not hand-tested) | `RESULTS.md` lists these as not yet tried by a person in Slint; the browser engine's behavior on all three systems is also unchecked here. |

## History, behavior by behavior

Every behavior of today's History page (`HistoryPage` in `views/pages.tsx`, `HistoryView` in `views/History.tsx`, `TranscriptRow` in `components/transcript.tsx`, `views/history.css` and `App.css`), and what the native page does.
"Proof" names where it is checked: `H`, `K`, `P`, `M` are the Windows proof's groups (`native/scripts/history.ps1`), "headless" is `native/tests/history.rs`, "unit" is `native/src/pages/history/tests.rs`, "engine" is `native/tests/history_engine.rs`.

| Behavior today | Native | Proof |
| --- | --- | --- |
| Dictations and Notes tabs, one Tab stop, the arrow keys between them; a tab change starts the view over | Done | H notes, headless |
| 25 entries a page, newest first; each with its date, its text clamped to three lines with "…", and "12 words \| model \| 4.6s audio" ("Note \|" first for a note) | Done | H list, unit |
| "1-25 of N local records" | Done | H list, unit |
| Previous and Next, off at the ends and while loading | Done | P long, unit |
| A page past the end (rows deleted elsewhere) shows the page before | Done | not checked by a proof |
| Search as you type, after a 180 ms pause; case-insensitive "contains" | Done | H search, unit |
| From and To dates: local days, From inclusive, To through its end | Done | H date-filter, unit |
| Typing the date's digits into the field | Different: the kit's field takes the arrow keys, Delete and its calendar, not typed digits | H date-filter |
| From and To limit each other's calendar (`min`, `max`): days after To and before From are shown but cannot be picked | Done (the kit's `DateFilter` takes `earliest` and `latest`); as in Chromium, they limit the calendar only, so a range typed (here: stepped) to end before it starts finds nothing | H date-limits |
| Sort: Newest, Oldest, Longest | Done | H sort, unit |
| Any filter change clears the selection | Done | unit |
| A check box per row; Select all and Deselect all for the page | Done | H combine, headless |
| Combine (n), on from two; the preview with "n selected, oldest first", Save as new entry, Copy (then "Copied"), Cancel, a click outside closes it | Done | H combine, H save-combined, headless |
| The preview and the keyboard | Different: Tab stays inside the preview (today's lets it walk to the page behind); nothing is focused until the first Tab, as today | H combine |
| See more and See less (a line break, or over 200 characters); open, six lines and then it scrolls inside | Done | H open, unit |
| A note's analysis under its text (model in small capitals) | Done | headless, pictures |
| Analyze with local LLM (Notes, analysis on), Re-run notes analysis, Analyzing... | Done | H notes, unit |
| Play recording and Stop playback; back to Play when the clip ends or fails | Different: the clip plays through the shell's own player on cpal, the library of the engine's sound cues (the engine has no clip player; today's uses the browser's); not heard on a runner, whose player is the fixture's | H playback, unit (decoding) |
| Copy to clipboard (the row leaves the selection) | Done | H row-buttons |
| Open in external editor | Done | H row-buttons, engine (the copy's file is the engine's) |
| Insert into focused app | Done; as today, a clipboard that could not be put back is said and then cleared by the reload that follows | H row-buttons |
| Delete with its dialog ("Delete this transcript?" or "…note?", the clip named when there is one), Working… until done | Done | H delete, headless, engine |
| Clear all (Dictations), off with nothing listed, its dialog; notes are kept | Done | H clear-all, headless, engine |
| Notes tab: "Dictate notes: hold ~ and tap Q", no Clear all | Done | H notes |
| Sync to GitHub (Notes, with GitHub backup on) | Left out: the GitHub credential is shared with an installed Scribe (`native/README.md`, "Known gaps"), and nothing in the shell starts a GitHub action before that is solved | |
| Settings opens Your data (Dictations) or Local AI (Notes) | Done | H settings, headless |
| The error line with Refresh | Done | H error, headless |
| "History is disabled…" when saving history is off | Done | unit (view), pictures not taken |
| "Loading transcript history..." on the first load only | Done | unit |
| Empty: "No local transcript records match this view yet." or the Notes wording | Done | H search, headless, pictures |
| A new dictation reloads the page shown | Done (the engine's `DictationTranscribed`) | not checked on a runner |
| A reload keeps the list where it was scrolled and the control that had the focus | Done (rows are updated in place) | not checked by a proof |
| The list fills its card; a few rows grow, each by the same amount | Done | pictures (geometry within 0.05 px) |
| Icon buttons' tooltips; the first row's open below, the last button's leftward | Done | pictures not taken |
| Every control a Tab stop in page order; a control reached in the list is scrolled into view | Done | K tab-order |
| Dates in the user's locale (`Intl.DateTimeFormat`) | Different: always the en-US form ("Dec 8, 2026, 5:39 AM"), in the computer's time zone | unit |
| The page starts fresh each time it opens | Done | H settings |
| Date groups in the list, an in-app editor | Not in today's page | |

## General, behavior by behavior

Every behavior of today's General page (`GeneralPage` in `views/pages.tsx`, `AppBehaviorSettings` in `views/Settings.tsx`, `UpdatesPanel.tsx`, the save in `updateSettings` of `App.tsx`, `App.css`), and what the native page does.
Built in one pass (2026-12-08); its Windows proof and the measured comparison with today's window came after (pull request #235).
"Proof" names where it is checked: "headless" is `native/tests/general.rs`, "unit" is `native/src/pages/general/tests.rs`, "pictures" is `native/tests/general_pictures.rs` (Midnight and Pewter, drawn in Inter on Linux), and a letter and name such as "G error" is a check of `native/scripts/general.ps1` on a hosted Windows runner, with real keys and mouse on the fixture engines.
"L boxes" is that script's `-Look`: in each of the five pictured states (default, update, error, compact, narrow), every box of the page (both cards, the six rows and their switches, the error line and Refresh, the release notes box, the Updates card's buttons and switches: 18 or 20 per state) beside today's page in its real WebView2 window, at 100, 125 and 150 percent; the check fails when an edge is more than one device pixel off or a state compares fewer boxes than it shows.
The native boxes are Slint's own layout of the page, computed headless on the runner in Segoe UI at each scale (`native/tests/general_pictures.rs`); the real native window's UI Automation boxes are recorded beside them for reference only (whole pixels), not checked.
Today's two layout boxes (the grid and the updates block) have no native counterpart and are named in the check's evidence as left out.
The worst edge is 0.11 device px at 100 percent, 0.57 at 125 and 0.18 at 150.

| Behavior today | Native | Proof |
| --- | --- | --- |
| Two cards side by side, "App" and "Updates", 8 px apart (6 px in Compact), as tall as the taller one | Done | pictures, L boxes, G cards |
| One column in a window 880 px wide or less | Done | pictures (`narrow`), L boxes |
| The page scrolls when the cards do not fit, with the bar in the 10 px gutter | Different: the page scrolls under a fixed top bar, where today's whole main column (the top bar too) scrolls | pictures (`narrow`) |
| The Compact window's tighter cards and rows | Done (the kit's `Card` and `SettingRow` take `compact`) | pictures (`compact`), L boxes |
| Six switches with today's names and sentences: Launch at startup (the Windows sentence), Minimize to tray, Open Scribe hotkey hides it, Notifications, Sounds, Developer settings | Done | headless, pictures, G cards |
| A flip shows at once and saves only that setting (`patch_settings`) | Done | headless (each switch reaches the engine with its own key), unit, G switches-mouse (a click on each), G switches-keyboard (Space on each, reached by Tab) |
| Every switch waits while a save runs | Done | unit |
| A refused save puts the switch back and shows the error line with Refresh; the line stays until the next save | Done | headless, unit, pictures (`error`), G error (a real click refused, the line, the next save clearing it) |
| The error line's place | On General the line and the cards under it are where today's are (L boxes, `error`); different: today's sits under the top bar for every page and stays when you leave General, the native one is General's own | pictures, L boxes |
| Refresh reads the settings again | Done (it reads the settings; today's reloads everything the window shows) | headless, G error (by mouse, and by Enter: it is the Tab stop before the first switch) |
| A change made elsewhere (the tray's "Launch at startup", Windows' Startup apps switch, another window) moves the switch | Done (the engine's `SettingsChanged`) | headless, unit |
| Launch at startup writes the sign-in entry | Different until the switch to the native build (still open, on purpose): the native shell refuses to write the entry (`NativeHost::set_launch_at_login`), so turning it on is refused and shows the error line, as the tray's tick goes back | not checked on the real engine |
| Minimize to tray and Developer settings take effect in the window (close to tray, the Developer page in the sidebar) | Done (the frame follows `SettingsChanged`) | not checked by a proof (the fixture engine sends no event) |
| Notifications, Sounds, Open Scribe hotkey hides it take effect in dictation and the hotkey | The engine's, as today | not checked |
| Updates card: status, the new version's notes, Install or Download, Check for updates, View releases, the two update switches and their sentences | Done (Stage 5's card, its buttons and switches now wired in the window) | headless (Install, Check, View releases, Automatically check), pictures (`default`, `update`), L boxes, U updates-mouse, U updates-keyboard (Check, View releases, Install updates automatically, Install) |
| "Get beta versions", the card's third switch, shown only when the engine offers the beta feed | Built (Stage 5's card) | headless in the card's own tests (`native/tests/update_screens.rs`, the switch shown and reaching the engine); not checked on the General page, in its pictures or on Windows: General's fixture offers no beta feed |
| Each setting found by the settings search (Ctrl+K) | Opens General and says the setting, but does not scroll to it or flash it (still open, as on every page) | not checked |
| Tab through the page in order | Done: after the top bar's Start, the six switches, then Check for updates, View releases and the two switches, then the window's Minimize; with an update on offer, the notes come before Install: their links, or the box itself when its notes scroll and hold no link, as a scrolling region is a stop in the browser only then (today's order checked in Chromium 148, not in today's window); with a link focused, the arrows, Page Up and Page Down, Home and End scroll the notes, as the browser scrolls the focused link's region | K tab-order, headless (`native/tests/update_screens.rs`: the keys from the link, and the box a stop that scrolls when its notes hold no link) |
| A control Tab reaches below the fold is scrolled into view | Different (still open): in a window too short for the page, a control Tab reaches below the fold is not scrolled into view; at today's sizes everything is in view | K tab-order (in view at 1120 x 760) |
| A switch flipped just before the page closes | Done: its save still reaches the engine (the save job holds the engine; only the page's own update waits on the page) | unit |
| Every control named for a screen reader | Done | K names |

## Microphone, behavior by behavior

Every behavior of today's Microphone page (`MicrophonePage` in `views/pages.tsx`, `MicrophoneView` in `views/Audio.tsx`, `Waveform` in `components/transcript.tsx`, `MsInput` and `Toggle` in `components/primitives.tsx`, `SettingRow` and `BlockedNote` in `components/layout.tsx`, the save in `updateSettings` of `App.tsx`, `App.css`), and what the native page does.
Built in one pass (2026-12-08).
"Proof" names where it is checked: `H`, `K`, `M` are the Windows proof's groups (`native/scripts/microphone.ps1`), "headless" is `native/tests/microphone.rs`, "unit" is `native/src/pages/microphone/tests.rs`, "pictures" is `native/tests/microphone_pictures.rs` (Midnight and Daylight, drawn in Inter on Linux), "Chromium" is `native/gallery/web/microphone-compare.mjs` (today's page in headless Chromium beside the golden pictures, every box within 0.26 px), "look" is `microphone.ps1 -Look`.

| Behavior today | Native | Proof |
| --- | --- | --- |
| Two cards side by side, "Input" and "Recording" (`minmax(0, 1.08fr) minmax(270px, 0.92fr)`), 8 px apart in every window size, each as tall as its own content | Done | pictures, Chromium, look |
| One column in a window 880 px wide or less; the Input card's badge stays at the right of its title | Done | pictures (`narrow`), Chromium |
| The Compact window's tighter cards and rows | Done | pictures (`compact`), Chromium |
| The page scrolls when the cards do not fit | Different, as General: the page scrolls under a fixed top bar | pictures (`advanced`) |
| The badge: Scanning while the devices are read, Ready, Needs attention on an error | Done | H input, H failing, unit, pictures (`error`) |
| The line under "Input": "Default input device (Realtek(R) Audio)" for the default, the saved device's name without Windows' "Microphone (…)", "-" while unknown, "No microphone found" | Done | H input, H none, unit |
| That line cut with "…", its whole name in a `title` tooltip | Different: no hover tooltip (a Slint window has none of its own); the whole name is the line's accessible name | not checked |
| "Your saved microphone isn't connected, so Scribe records with the default microphone instead." (or "the first microphone it finds") | Done | H fallback, unit, pictures (`fallback`) |
| The error line with Refresh (the devices could not be listed, a test failed, the engine's recording error), which reads the devices again | Done | H failing, H record-fails, headless, unit, pictures (`error`) |
| The waveform: the pill's rolling bars fed the engine's levels, easing back to rest when the recording ends | Done (the pill's engine, `wave.rs`); the frames run only while the bars move, where today's animation frame runs all the time | unit, pictures (`testing`) |
| The meter: the level, at least 4%, back to rest when the dictation state leaves Recording (a test clip leaves it where it was, as today) | Done | H level, unit |
| The Microphone drop-down: "Default input device (…)", then every device as the engine names it, " (default)" after the default one; a saved, connected device is chosen, else the default | Done | H input, unit |
| Its text at the label's 11 px and 760 (`font: inherit`) | Done (the kit's `DropDown` takes a size and weight) | pictures, Chromium |
| Choosing saves `selectedMicId` (null for the default), reads the devices again, and waits while a save runs | Done | H choose-mouse, H choose-keys, headless, unit |
| A device the engine marks unavailable is a disabled option | Not built: the engine never lists one (`is_available` is always true), and the kit's list has no disabled option | |
| The open list | Different (approved): the kit's own list, not Chromium's | H choose-mouse |
| Choosing in the open list with the mouse, or with the arrow keys and Enter inside it | Done with the kit's `DropDown` fix from pull request #234 (the Dictation page), which this page takes from main: before it, a click on an option saved nothing and the open list did not take the keyboard. The closed drop-down's arrow keys choose too | H choose-mouse, headless (a click on an option saves it), H choose-keys |
| Record test: a 1.6 s clip, "Testing..." while it records, off while testing, while the devices are read or after an error | Done | H record-play, headless, unit, pictures (`testing`) |
| Record test also waits while the top bar's Start or Stop runs (`recordingBusy`) | Different: the native top bar has no busy state, so Record test does not wait on it; the engine refuses a test during a recording and the error line says so | not checked |
| After a test, the devices and the settings are read again | Done | unit |
| An off microphone (muted, blocked, missing, silent, lost) adds nothing: the engine already gave its cue and notification | Done | H record-fails, headless, unit |
| Play test: the last clip, "Playing..." until it ends, off until a test was recorded on this visit of the page | Different: the clip plays through the shell's clip player on cpal, the engine's sound library (owner decision, "Clip playback" in `docs/NATIVE-PHASE3.md`), not the web view's audio element; not heard on a runner, whose player is the fixture's | H record-play, headless, unit |
| A clip that cannot be read or started says why under the buttons | Done | not checked |
| A clip the player cannot decode | Different: the native player decodes before it starts, so the page says why under the buttons; today's audio element fails later, in `audio.onerror`, which only puts Play test back and says nothing | not checked |
| Leaving the page while a clip plays lets it finish | Done (the page does not stop the player) | not checked |
| Silence trim, Auto-stop on silence, Live transcription: a flip shows at once and saves only that setting; every setting waits while a save runs | Done | H switches, headless, unit |
| A refused save puts the setting back and shows the error line with Refresh until the next save | Done; the line is on the page above the cards, where today's sits under the top bar for every page (as General) | H save-error, headless, unit |
| "Advanced timing", closed when the page opens | Done | H advanced, headless |
| Its seven rows, with "Off because Auto-stop on silence is off.", "Off because Live transcription is off." or "Off because Split on pause is off." under a setting another turns off, which then takes no input | Done | H advanced, headless, unit, pictures (`blocked`) |
| A long setting name wraps ("Silence stops any recording after (ms)") | Done (the kit's `SettingRow` name wraps) | Chromium (`advanced`) |
| The millisecond fields: digits only, "≈ 1 min" under them as typed, saved on leaving the field or Enter, kept within their bounds (200 to 10000, 10000 to 25000, 60000 to 3600000, at least 1000, 1, and the shortest recording), an empty field back to the stored value | Done | H fields, headless, unit |
| Enter in a field leaves it (blur) | Different: Enter saves and the focus stays in the field | H fields |
| "More" after a description shows the rest of it in its place | Done | H more, headless |
| "More" is named "More about <setting>" for a screen reader | Done (the kit's `SettingRow` takes `more-label`) | H more, K tab-order, headless |
| A save the page shows is made even when the page closes before the engine answers | Done | unit |
| A test clip recording does not hold up a save | Done (the test records on a thread of its own) | unit |
| Reading the devices does not hold up a save (`loadMicrophones` is a call of its own) | Done (the list is read on a thread of its own) | unit |
| A test clip that ends after the page closed changes nothing on the page opened next | Done (the closed page's controller is detached) | headless, unit |
| A change made elsewhere (another window, the tray) moves the controls | Done (the engine's `SettingsChanged`) | headless, unit |
| Each setting found by the settings search (Ctrl+K) | Opens Microphone and says the setting, but does not scroll to it or flash it | not checked |
| Tab through the page in order | Built: the drop-down, Record test, Play test, the three switches, Advanced timing, then each row's field, "More" and switch | K tab-order |
| A control Tab reaches below the fold is scrolled into view | Not built (as General) | not checked |

## Your data, behavior by behavior

Every behavior of today's Your data page (`YourDataPage` in `views/pages.tsx`, `DataPrivacyView` and `FolderRow` in `views/DataPrivacy.tsx`, `SyncView part="files"` in `views/Sync.tsx`, the saves and "Last transcript" in `App.tsx`, `dataprivacy.css`, `sync.css`, `App.css`), and what the native page does.
Built in one pass (2026-12-08).
"Proof" names where it is checked: `D`, `K`, `M` are the Windows proof's groups (`native/scripts/your_data.ps1`), `L` its look beside today's; "headless" is `native/tests/your_data.rs`, "unit" is `native/src/pages/your_data/tests.rs`, "pictures" is `native/tests/your_data_pictures.rs` (with `native/gallery/web/your_data-compare.mjs`, today's page in headless Chromium beside them: every box within 0.21 px in every measured scene).
The native boxes in `L`'s box check come from that headless layout, laid out at the device scale and window size of the run, not from the running window; the running window's own pictures are compared pixel by pixel beside them.

| Behavior today | Native | Proof |
| --- | --- | --- |
| A two-column grid: History and On this device, then Export to a file and Restore from a backup; the cards of a row as tall as the taller one, 8 px apart (6 px in Compact); one column at 880 px wide or less | Done | pictures (`default`, `compact`, `narrow`), L |
| The page scrolls when the cards do not fit | Different, as General's: the page scrolls under a fixed top bar, where today's whole main column (the top bar too) scrolls | pictures (`narrow`) |
| Keep history, Keep dictations for (7, 30, 90, 365 days, Forever), Keep notes for, Save audio clips, with today's names and sentences | Done | headless, D settings, pictures |
| A change shows at once and saves only that setting (`patch_settings`); every setting waits while a save runs | Done | headless, unit, D settings |
| A refused save puts the setting back and shows the error line with Refresh, until the next save | Done | headless, unit |
| That error line's place | Different, as General's: on the page, above the cards; today's sits under the top bar for every page | not pictured |
| "Keep history is off: new dictations aren't saved, notes still are." under Keep dictations for and Save audio clips while Keep history is off | Done (said to a screen reader as a text: the kit's `SpokenLabel`) | headless, D settings, pictures (`history-off`) |
| "More" after Save audio clips' sentence opens "Clips go when their dictation does." | Done (the kit's `FlowText`, whose second line this page found misplaced and fixed) | headless (the row's sentence after Enter on More is asserted word for word), D settings (on Windows only that More gives way: UI Automation's HelpText does not carry the row's description) |
| A change made elsewhere moves the settings | Done (the engine's `SettingsChanged`) | headless, unit |
| Data, Models, Logs, Failed recordings: the name, what it holds, Open and Copy path; Models is the data folder's `models`, with its separator | Done | headless, D folders, unit |
| The full path as the row's tooltip (`title`) | Different: the path is the row's accessible description (a screen reader says it), with no tooltip drawn, as the native window's other `title`s | headless (`tests/your_data.rs` asserts the Data and Models rows' descriptions are the fixture's paths); on Windows only that the four rows are named groups (K names), since UI Automation's HelpText does not carry the description |
| Copy path shows a check ("Path copied", accent) for 1.6 s; a copy that fails is quiet; no path yet, no copy | Done (the clipboard is written off the interface thread; a copy again within 1.6 s keeps the check for 1.6 s from then, where today's first timer can take it away early) | headless, D folders, unit |
| The save and open dialogs leave the page working (today's `on_dialog_thread`: each dialog on a thread of its own) | Done: each dialog runs on a thread of its own, so a setting saves, a clear runs and its dialog closes while one is open; as today's, the dialog has no parent window | unit (a save and a clear while the fixture's dialog stays open) |
| What was asked just before the page or window closes (a setting, a clear confirmed) | Done: it still reaches the engine, and a confirmed clear's dialog is told it is done | unit (calls queued, the page dropped, every call heard) |
| After a clear or a restore, today's `actions.refresh()` reloads all the window's data | Different: the page reads its settings again, the one part of that data it shows; Home's and History's figures are their own pages' to read when they open | unit |
| A folder that cannot be opened, or a data folder that cannot be read: the card's error line with Refresh, which reloads and keeps the line until the next open or clear | Done | headless, D error, pictures (`error`) |
| Last transcript ("Clearing..." while it runs); a failure goes to the window's error line | Done | headless, D deletes, unit |
| All history: the danger dialog "Clear transcript history?" with today's words, Working… while it clears; notes are kept | Done (the frame's danger dialog; the engine's `clear_transcript_history`) | headless, D deletes, pictures (`clear`) |
| A clear that fails | Different: the dialog closes and the card's error line says why; today's dialog stays open over the error | headless, unit |
| Export format (Markdown, CSV, JSON) and What to export (All transcripts, Notes only, Dictation only), Export… with the save dialog in the data folder, "scribe-export-<date>.<ext>"; "Exported to <path>"; a cancelled dialog says nothing; Exporting… | Done (the save dialog is `rfd`, the Tauri app's library and version, Windows only) | headless, D export, unit, pictures (`exported`) |
| The export row: the drop-downs share the room (120 to 190 px), the button under them when the three do not fit | Done | pictures (`compact`), L |
| Choose backup… with the open dialog (JSON); Checking…; the restore dialog with the file's name, its counts, the existing ones and "Replace existing transcript data" when there are any; Restore or Restore and replace, Working…; the result line ("Restored 12 transcripts. Replaced 2 existing transcripts."); a refused restore keeps the dialog and says why | Done | headless, D restore, unit, pictures (`restore`, `restore-replace`) |
| The restore dialog's check box | Different: today's takes the global `input` rule (full width, 28 px tall) and squeezes its two lines into a narrow column; the native one is a 13 px check box beside them, as the markup means (today's to be fixed in `sync.css`, not here) | pictures (`restore-replace`, not measured) |
| The dialogs and the keyboard | Different, as the frame's dialogs: Tab and Shift+Tab stay inside (today's let the focus walk to the page behind); the confirm button has the focus, Escape and a click beside them cancel. A held Space or Enter on All history (or History's Clear all) opens the dialog and confirms nothing: the kit's buttons act on a key's first press only | headless (held keys on All history and History's Clear all), D restore |
| The cards' result and error line (`.sync-status-line`) in the next cell, 2 px up | Done | pictures (`exported`) |
| The GitHub backup's status and activity that `SyncView` reads as it mounts (whose failure would show on this page's line) | Left out: this page shows only the export and restore part, and the shell does not read the GitHub credential (`native/README.md`, "Known gaps") | |
| Every control a Tab stop in page order | Done | K tab-order |
| Each setting found by the settings search (Ctrl+K) | Opens Your data and says the setting, but does not scroll to it or flash it | not checked |
| The page starts fresh each time it opens ("More" closed, the default export choices) | Done | headless |

## Appearance, behavior by behavior

Every behavior of today's Appearance page (`AppearancePage` in `views/pages.tsx`: `ThemesView` in `views/Themes.tsx` with `lib/customTheme.ts`, `PillColorSettings` in `views/Settings.tsx`, `WindowSizeSettings` in `views/DataPrivacy.tsx`, the save in `updateSettings` of `App.tsx`, `App.css`, `views/dataprivacy.css`), and what the native page does.
"Proof" names where it is checked: `A`, `K`, `L` are the Windows proof's groups (`native/scripts/appearance.ps1`), "headless" is `native/tests/appearance.rs`, "unit" is `native/src/pages/appearance/tests.rs`, "pictures" is `native/tests/appearance_pictures.rs` (Midnight, Pewter and the custom theme, drawn in Inter on Linux), "Chromium" is `native/gallery/web/appearance-compare.mjs` (today's page in headless Chromium beside the golden pictures, boxes edge by edge).

| Behavior today | Native | Proof |
| --- | --- | --- |
| The "Color theme" card over the "Pill colors" and "Window size" cards side by side, 8 px apart (6 px in Compact), the lower two as tall as the taller | Done | pictures, Chromium (every box within 0.11 px in Inter at 1120 x 760, 960 x 660, 860 x 660 and 1320 x 880), L |
| One column for the lower cards in a window 880 px wide or less | Done | pictures (`narrow`), Chromium |
| The page scrolls when the cards do not fit | Different: the page scrolls under a fixed top bar, as General's | pictures (`narrow`) |
| The Compact window's tighter cards and rows | Done | pictures (`compact`), Chromium |
| The Large window's thicker theme cards (`min-width: 1280px` and `min-height: 840px`) | Done (the kit's `ThemeCard` takes `large`) | pictures (`large`), Chromium |
| "For this window. The floating pill has its own colors below." | Done | headless, A cards |
| Seven theme cards (Midnight, Ocean, Slate, Emerald, Violet, Pewter, Custom) in a grid of columns at least 165 px wide, each with its five swatches, name and line; Custom's swatches are the user's five colors | Done | unit, pictures, Chromium |
| The chosen card (the stored theme, Midnight when none is stored) has the accent outline, glow and check; an unknown stored theme marks no card | Done | unit, headless, A cards |
| A card clicked, or Space or Enter on it, saves the theme (`patch_settings`); each card is a Tab stop | Done | headless (mouse and keys), A theme-mouse, A theme-keys, K tab-order |
| The whole window repaints in the theme at once | Done: the page saves, the engine sends `SettingsChanged`, and the window follows it, as every window follows it today | headless (the window's `Theme`), A theme-mouse (the window's background read off the screen) |
| The cards but the chosen one wait while a save runs | Done | unit |
| Custom chosen: the line about deriving the rest and five color fields (Background, Surface, Accent, Text, Muted text) in a grid of columns at least 160 px wide | Done | headless, A custom, pictures (`custom`) |
| Each custom color's code beside its input, in capitals | Different: on one line in the `code` chip; today's chip is squeezed by the input and wraps the code onto three lines (`overflow-wrap: anywhere`), a fault of today's page, so the native custom fields are 34.7 px shorter and everything under them moves up by that much | pictures (`custom`), Chromium, L (edges under the fields excused) |
| A color input (`input type="color"`) opens the system's picker; any color can be chosen | Different (approved, `docs/NATIVE-PHASE3.md`): the kit's `ColorField` in today's box (96 x 28 in a row, the rest of the width beside the code), with the color inside as Chromium draws it; it opens a palette of 18 swatches and a code field, focused with the code selected, where any `#rrggbb` can be typed; Enter or Escape closes it and the field keeps the focus. Each swatch is a button named by its code ("#38bdf8"), reached by Tab from the code field in order, picked by Enter, Space, a click or a screen reader's default action; Escape on a swatch closes the palette. Shift+Tab out of the code field to the last swatch was not seen working on Slint's testing platform, so it is not claimed | headless, A code, A escape, A swatch, A swatch-keys |
| A color chosen is saved at once (`customTheme` with all five, or `pillColorNormal`, `pillColorNote`, `pillColorBackground`) | Done: a swatch at once, a typed code once it is six hex digits (with or without `#`, saved in lower case); a code half typed is kept in the palette's field, marked, and not saved, and it goes when the palette opens or closes, so the code beside the color is always the stored one | unit, headless, A code, A swatch |
| A save that fails, then a later save of the same setting: the later one carries the first one's value back (it was put back on the page) | Same as today's | not checked |
| The color inputs wait while a save runs | Different: they stay usable and their saves run in order, so typing in the palette never loses the focus | unit |
| "Pill colors": Pill color, Note pill color, Pill background, each with its line and color input | Done | headless, pictures |
| A refused save puts the old value back and shows the error line with Refresh until the next save | Done | unit, headless, A error |
| The error line's place | Different: on the page, above the cards, as General's | pictures (`error`) |
| "The size Scribe opens at. Now W x H." with the window's size as it changes | Done | unit, headless, A presets, A keep |
| Compact 960 x 660, Standard 1120 x 760, Large 1320 x 880; the one the window is at (within 2 px) has the accent border and ring | Done | unit, headless, pictures |
| A preset clicked resizes the window and saves the size the window got as the size Scribe opens at (`save_window_size`, logical pixels; Windows makes the window smaller than a preset that does not fit the screen, as at 150 percent on 1920 x 1080); each preset a Tab stop | Done: the size saved is the one the window reports after the resize, or its size 400 ms later when no resize comes (it was already there) | unit (a clamped window), headless (mouse and keys), A presets (the window's client area read back) |
| Keep the current size (off at a preset and while a save runs) saves the window's size; "Saving..." while it saves | Done: the size saved is the window's own, as the page follows it from the window's resizes (today's command reads it from the host) | unit, headless, A keep |
| A save asked for just before the page closes | Done: it still reaches the engine (the page's queue holds the engine) | unit |
| Tab through the page in order, focus scrolled into view | Done for the order (K tab-order); a control Tab reaches below the fold in a scrolling window is not scrolled into view, as on General | K tab-order |
| The window size card's own error line with Refresh | Done | unit, headless |
| Each setting found by the settings search (Ctrl+K: Color theme, Pill colors, Window size) | Opens Appearance and says the setting, but does not scroll to it or flash it | not checked |
| Every control named for a screen reader | Done: cards are radio buttons named by the theme or the size, each color field a group with its swatch button ("Background color: choose a color") | K names |

## Dictation, behavior by behavior

Every behavior of today's Dictation page (`DictationPage` in `views/pages.tsx`, `OutputSettingRows` in `components/OutputSettings.tsx`, `PillSettings` in `views/Settings.tsx`, the save in `persistSettings` of `App.tsx`, `App.css`), and what the native page does.
"Proof" names where it is checked: `D`, `K`, `M`, `L` are the Windows proof's groups (`native/scripts/dictation_page.ps1`), "headless" is `native/tests/dictation_page.rs`, "unit" is `native/src/pages/dictation_page/tests.rs`, "pictures" is `native/tests/dictation_page_pictures.rs` (Midnight and Daylight, the theme today's app names Pewter, drawn in Inter on Linux).

| Behavior today | Native | Proof |
| --- | --- | --- |
| Two cards one under the other, "After you dictate" and "Floating pill", 8 px apart (6 px in Compact) | Done | pictures, L |
| The Compact window's tighter cards and rows | Done (the kit's `Card` and `SettingRow` take `compact`) | pictures (`compact`), L at 150% |
| After dictation: Insert at cursor, Copy only, Save only, each option its label's width; the words under it for the chosen one, two of them naming the Paste last transcript hotkey (`formatHotkey`) | Done | D after-mouse, headless, unit |
| The options are buttons with "pressed" for a screen reader | Different: the kit's segmented control is one Tab stop with the arrow keys inside (`native/ui/kit/README.md`), so the options are tabs of a tab list with "selected"; the arrow keys take the focus to the option they choose, so Tab and Shift+Tab then leave the control | K tab-order, D after-keys, headless (Right then Tab, Left then Shift+Tab) |
| Insert method, shown only with Insert at cursor: a 250 px drop-down of three ways, its words for the chosen one, the paste-and-restore words ending with the Windows clipboard-history sentence | Done | D method-mouse, D method-keys, headless, unit |
| Copy only and Save only leave the paste method alone; copy-and-paste reads as "Paste, leaves it on the clipboard" whatever the stored paste method | Done (`outputSettingsFor`, `insertMethodOf`) | unit |
| Show floating pill switch | Done | D pill, headless |
| Pill style: Dot, Waveform, Waveform and text; with the pill off it stays usable and says "Not shown while Show floating pill is off." | Done | D pill, headless, pictures (`pill-off`) |
| The note under Pill style is read by a screen reader (`role="note"`) | Done (the kit's `SpokenLabel`, from Your data #237): said as a text | headless |
| A change shows at once and saves only the fields that changed (`changedSettings`, `patch_settings`) | Done | headless (each control reaches the engine with today's patch), unit |
| Every control waits while a save runs | Done | unit |
| A refused save puts the control back and shows the error line with Refresh; the line stays until the next save | Done | D error, headless, unit, pictures (`error`) |
| A refused save puts back only the keys it tried to change | Different: the page puts back all four of its fields as they were before the save; with no other change in between the result is the same | unit |
| The page shows the stored settings from its first frame (the window has them already) | Different: the page draws the defaults until its first read of the settings finishes, a frame or two | not checked |
| The error line's place | Different: on the page, above the cards, as General's; today's sits under the top bar for every page and stays when you leave Dictation | pictures |
| Refresh reads the settings again | Done (it reads the settings; today's reloads everything the window shows) | D error, headless |
| A change made elsewhere (the Paste last transcript hotkey, another window) moves the controls and the words | Done (the engine's `SettingsChanged`) | headless, unit |
| Paste permission rows (macOS Accessibility, the Wayland portal) | Not needed: Windows only | |
| The tray's "Settings" item and the route `settings` open this page | Done (`nav::route_to_page`) | headless |
| The drop-downs' open list picks a row with one click, and takes the arrow keys and Enter | Done; the kit's list let its key handler swallow the first click and never took the keyboard, fixed for every drop-down (`native/ui/kit/select.slint`) | D method-mouse, D method-keys, D pill, headless |
| A drop-down (a native `select`) takes type-ahead letters and Home and End, its open list's rows are selectable options to a screen reader, Tab with the list open closes it and moves on, and a click outside closes it | Not built in the kit's `DropDown`: no type-ahead, no Home or End, the rows are not exposed as selectable, Tab with the list open does nothing, and a click outside closes the list without resetting its `popup-shown` state | not checked |
| Each setting found by the settings search (Ctrl+K) | Opens Dictation and says the setting, but does not scroll to it or flash it | not checked |
| Tab through the page in order | Done | K tab-order, headless |
| A control Tab reaches below the fold is scrolled into view | Not built, as on General; it does not arise here, since the page fits without scrolling at the smallest window (820 x 540, Compact cards), the error line included | not checked |
| A save made just before the page or the window closes is still saved | Done (a queued save holds the engine, not the page) | unit |

## Known gaps

These are the rows where Windows, macOS and Linux differ or are unchecked in today's app.
No gap is fixed by the pull request that adds this file.

Differs between systems:

- Whisper cannot stay loaded on macOS and Linux, and GPU acceleration probing works only on Windows.
- The speech engine's graphics card memory and commit are shown on Windows only; macOS and Linux show RAM alone.
- No note chord, hold-to-talk or modifier-only hotkeys on macOS and Linux; default hotkeys differ.
- Paste: macOS needs Accessibility, Linux needs the Wayland portal grant or falls back to copy only.
- Microphone-off: muted and privacy-switch detection exists only on Windows, and messages say "in Windows". The live mute-switch check (ending a recording 0.3 s after the press) is Windows only; macOS and Linux say so at the stop.
- Updates install in-app on Windows only; macOS, Linux and MSI installs update by hand.
- Beta versions are offered only to Windows copies installed with the setup.
- Start at sign-in differs per OS; the Startup apps switch sync is Windows only.
- Notification sender rules differ per OS.
- The pill may draw solid on Linux.
- The pill never takes the foreground. On Windows it is a no-activate topmost tool window (`WS_EX_NOACTIVATE`, `WS_EX_TOOLWINDOW`, no `WS_EX_APPWINDOW`), shown and hidden with `SetWindowPos` and `SWP_NOACTIVATE` (`app/src-tauri/src/pill_window.rs`). A plain show activates it, and a game in full screen minimizes when it loses activation.
  A mouse-down in the pill's web view still activates it, so over a full-screen app (a Direct3D app in exclusive full screen, or a window with no title bar covering its monitor) the pill is display only on Windows: clicks and drags go through to the app, and the hotkey stops the dictation. Over any other window it keeps its click to stop, drag and Copy.
  macOS and Linux keep Tauri's show and hide and the pill's mouse actions everywhere; whether those can take the focus there has no recorded check.
  The Slint shell's pill must not be activated when shown and must stay out of the taskbar and Alt+Tab; if it can take clicks without activating (a native no-activate window), it can keep them over full-screen apps too.
  The Windows end-to-end scenarios "Over a full-screen game" and "Over a normal window" check it.
- The selection transform's capture depends on per-OS permissions.

Unverified (cannot tell from the code):

- Start-failure guard and session end on macOS and Linux.
- Opening links and the GitHub sign-in on macOS and Linux.
- Sounds on macOS and Linux.
- Second launch handling on macOS.
- Tray icon and menu, and minimize to tray, on macOS and Linux.
- Frontend-written error messages (what Slint must copy).
- Accessibility and input methods, in the Tauri web view and in Slint.
