# Changelog

## 0.22.0 - 2026-12-28

**This is a new Scribe.** It is the same app, rebuilt to run natively on Windows without a web view. Your settings, history, notes, words, models and GitHub sign-in stay where they are. Want the old one back? [Go back to 0.21.2](https://github.com/n8watkins/scribe/blob/main/docs/BETA.md#going-back-to-the-release).

### New

- Send your voice instead of text by tapping Shift while you talk, copy a dictation's recording from History, and browse for or drop a file to transcribe. Pastes finish sooner, and the pill, hotkeys, backups, model downloads and terminal text got fixes.
- The Hotkeys page and Home now show how to paste your voice: tap Shift while you talk and your recording is pasted as a .wav file, for AI chats that can listen.

### Fixed

- Keep a soft last phrase after a pause in the live transcript ([#328](https://github.com/n8watkins/scribe/pull/328))
- Keep softly spoken words and the first word after a pause ([#343](https://github.com/n8watkins/scribe/pull/343))
- Type nothing for a click or breath, and never leave out very quiet speech ([#344](https://github.com/n8watkins/scribe/pull/344))
- Keep dictations and replacements GitHub already has when they leave this PC ([#339](https://github.com/n8watkins/scribe/pull/339))
- Keep the replacements list, and say why when Scribe cannot start ([#340](https://github.com/n8watkins/scribe/pull/340))
- Never delete history or recordings without asking or by mistake ([#341](https://github.com/n8watkins/scribe/pull/341))
- Start the next dictation right after a stop, without losing words ([#345](https://github.com/n8watkins/scribe/pull/345))
- Say when a dictation did not land, and keep the text where you can paste it ([#342](https://github.com/n8watkins/scribe/pull/342))
- Dictations, notes and selected text for a server on your own PC no longer go through a proxy, and no longer appear in logs or notifications when the Local AI server refuses them. The Local AI page now says when its server is not on this PC.
- GitHub backup now sends only the days that changed, newest first, and tries again by itself when GitHub refuses or you are offline.
- Scribe now says when it needs a speech model and uses the first one you download. Light themes are readable, a download that gets no data for 60 seconds stops with a message, and dialogs that delete something open on Cancel.
- A delete you confirm in History now always happens, even if you close the window while a note is being analyzed. "Clear all" keeps anything you dictate after you confirm.
- Scribe keeps your last word when you stop a dictation and start the next one right away, also with a microphone that is slow to deliver its sound.
- A pause no longer ends your dictation after 1.5 seconds on microphones that go fully silent between words: it goes on until you stop it or your silence limit is reached. If the microphone stays silent for 10 seconds, Scribe tells you to check its mute switch and keeps recording.

## 0.21.2 - 2026-12-16

_Maintenance release: no user-facing changes._

## 0.21.1 - 2026-12-16

_Maintenance release: no user-facing changes._

## 0.21.0 - 2026-12-16

### New

- On macOS and Linux, Scribe now tells you the platform is paused: this version keeps working, and updates continue on Windows only for now.
- Scribe now pastes into the app you're in when you stop dictating, even if you started somewhere else; it still won't paste if you switch apps while it finishes.

### Fixed

- When your microphone's mute switch is on, Scribe now stops by itself right after you press the key, plays one error sound and shows a notification, instead of recording until you press again; an unplugged microphone mid-dictation is handled the same way.
- Code in release notes shows inside its sentence, not on a line of its own ([#230](https://github.com/n8watkins/scribe/pull/230))
- A crafted link in release notes can no longer open a GitHub page outside Scribe's own repository.
- Pressing the dictation key and saying nothing no longer types phantom text like "Thank you."; a recording with nothing heard is kept and can be transcribed anyway from the notice or History.
- A model download you start from Models and language can now be canceled there, and a failed or canceled download goes back to Download or Retry without pressing Refresh.
- A file path pasted with quotes around it, as Explorer's "Copy as path" gives it, now works in Transcribe a file.
- A custom word list no longer ends in a broken emoji or accent ([#263](https://github.com/n8watkins/scribe/pull/263))
- With "Save audio clips" on, a dictation's recording is no longer lost if Scribe is closed or crashes right after you stop talking; it is kept in the failed recordings folder instead.
- If Scribe can't save a dictation that was not pasted, such as a note, its recording is now kept in the failed recordings folder instead of being deleted.
- Long dictations no longer split words with a space ("orche stration", "they 're") or leave stray commas and periods where the live transcript joined its pieces.

### Faster

- Long dictations no longer use more memory the longer you talk.
- Text appears sooner after you stop dictating: Scribe no longer waits for its extra silence check unless the words could be the speech model's filler for silence.
- The first dictation after starting Scribe is ready sooner, because Scribe no longer re-checks your graphics card on every start, and Scribe does less work while it sits idle.
- A dictation now survives the disk pausing for up to two minutes, a disk too slow to keep up is caught early instead of at the stop, a long recording is no longer marked failed because saving it took more than 10 seconds, and a recording Scribe was closed on before transcribing is kept instead of cleaned up.

## 0.20.0 - 2026-12-08

Dictating over a full-screen game no longer minimizes it. The items under New are groundwork for the coming native Windows version and do not change the app yet.

### New

- Floating pill and tray on the real engine ([#217](https://github.com/n8watkins/scribe/pull/217))
- Update screens for the native shell ([#222](https://github.com/n8watkins/scribe/pull/222))
- The main window frame ([#221](https://github.com/n8watkins/scribe/pull/221))
- Update banner and overlay in the main window ([#223](https://github.com/n8watkins/scribe/pull/223))

### Fixed

- Dictating over a full-screen game no longer minimizes it. Over a full-screen app the pill is display only, and the hotkey stops the dictation.

## 0.19.0 - 2026-12-07

### New

- Scribe shows the speech model's RAM and graphics memory separately, and you can choose how long the model stays loaded after a dictation.

### Fixed

- No error sound when a dictation simply hears nothing ([#215](https://github.com/n8watkins/scribe/pull/215))

## 0.18.0 - 2026-12-07

### New

- Scribe now installs its own updates on Windows and waits until you finish dictating before it restarts.
- You can now opt in to beta versions of Scribe in General, Updates, and go back to stable at the next release.

## 0.17.0 - 2026-12-07

### New

- Scribe now plays an error sound and tells you why when your microphone is muted, blocked or missing, or sends no sound.

### Fixed

- Scribe no longer loads and unloads the Parakeet speech model over and over when no Whisper model is downloaded, and quitting stops the speech engine right away.
- A failed paste or copy after dictating now shows one error instead of two.
- Updates close Scribe cleanly before installing ([#179](https://github.com/n8watkins/scribe/pull/179))

## 0.16.3 - 2026-11-25

### Fixed

- Windows shows n8builds.dev as Scribe's publisher ([#138](https://github.com/n8watkins/scribe/pull/138))

## 0.16.2 - 2026-11-25

### Fixed

- Scribe starts at sign-in again and shows in Windows' Startup apps ([#136](https://github.com/n8watkins/scribe/pull/136))

### Safer

- Update url, cookie and hono lockfile entries past new advisories ([#135](https://github.com/n8watkins/scribe/pull/135))

## 0.16.1 - 2026-11-10

### Fixed

- Create windows after setup manages backend state ([#124](https://github.com/n8watkins/scribe/pull/124))
- Home's transcript box fills its card, and What's new no longer moves Home ([#125](https://github.com/n8watkins/scribe/pull/125))

## 0.16.0 - 2026-11-10

### New

- Replacements live in a text file, and Home and the window fit better ([#122](https://github.com/n8watkins/scribe/pull/122))

## 0.15.0 - 2026-11-10

### New

- Every page fits the window, with bigger stats, release history and window size presets ([#118](https://github.com/n8watkins/scribe/pull/118))
- Settings follow the selected engine, with a custom words limit and a setup row on Home ([#119](https://github.com/n8watkins/scribe/pull/119))

### Fixed

- Home shows the microphone Scribe will record with, even when the saved one is unplugged ([#115](https://github.com/n8watkins/scribe/pull/115))
- Deleting a model or transcript asks in a Scribe dialog, not a browser popup ([#116](https://github.com/n8watkins/scribe/pull/116))
- Pages no longer shift sideways when a scrollbar appears ([#117](https://github.com/n8watkins/scribe/pull/117))
- Switching models during a dictation applies from the next one ([#120](https://github.com/n8watkins/scribe/pull/120))

## 0.14.0 - 2026-11-09

### New

- See which speech model is loaded and its memory, and unload it between dictations ([#110](https://github.com/n8watkins/scribe/pull/110))
- Parakeet v3 from NVIDIA is a new speech engine next to Whisper: fast on a CPU, with punctuation built in, for 25 European languages

### Fixed

- A loaded speech model no longer keeps running after Scribe crashes or is closed from Task Manager

## 0.13.0 - 2026-11-09

### New

- Recordings no longer stop at 10 minutes while you are talking ([#101](https://github.com/n8watkins/scribe/pull/101))
- On Wayland, Scribe pastes into every app and its hotkeys work everywhere ([#107](https://github.com/n8watkins/scribe/pull/107))

### Fixed

- A slow app gets the dictation, not your old clipboard ([#108](https://github.com/n8watkins/scribe/pull/108))

## 0.12.0 - 2026-11-09

Scribe now has beta builds for macOS and Linux, and the bundled SQLite gets a security fix.

### New

- Hotkeys that register on macOS for new installs ([#71](https://github.com/n8watkins/scribe/pull/71))
- Keep the GitHub token in the freedesktop Secret Service ([#73](https://github.com/n8watkins/scribe/pull/73))
- Word platform-specific copy for Linux and macOS ([#75](https://github.com/n8watkins/scribe/pull/75))
- Paste, typing and selection capture on macOS ([#72](https://github.com/n8watkins/scribe/pull/72))
- Ask for the macOS Accessibility permission that pasting needs ([#76](https://github.com/n8watkins/scribe/pull/76))
- MacOS (universal .dmg) and Linux (.deb and AppImage) beta downloads on every release

### Fixed

- On the Mac and Linux betas, About now tells you when a new version is out and links to the download, instead of showing an update error

### Safer

- Updates are unpacked with a patched zip library.
- The bundled SQLite database engine is updated to fix a security issue (CVE-2026-119375)

## 0.11.0 - 2026-10-28

The Last transcript card now shows what really happened to your clipboard, discarded or timed-out recordings keep their stop reason, and the paste, focus and clipboard code moved into a platform layer as groundwork for Linux and macOS builds.

### New

- Record from the microphone on Linux ([#63](https://github.com/n8watkins/scribe/pull/63))
- Paste, type out and transform selected text in X11 apps on Linux ([#64](https://github.com/n8watkins/scribe/pull/64))
- Hotkeys that work on Linux for new installs ([#66](https://github.com/n8watkins/scribe/pull/66))

### Fixed

- A discarded or timed-out recording keeps its stop reason ([#65](https://github.com/n8watkins/scribe/pull/65))
- Show what really happened to the clipboard on the Last transcript card ([#69](https://github.com/n8watkins/scribe/pull/69))

## 0.10.0 - 2026-10-28

A reorganized Scribe: settings are grouped, Ctrl+K finds any setting, and Home shows your stats. Scribe's windows stay responsive while it transcribes, and settings changed in one window are no longer undone by another.

### New

- Grouped sidebar with Ctrl+K settings search, stats on Home, History and Notes as tabs ([#57](https://github.com/n8watkins/scribe/pull/57))
- Show release notes before updating, once after an update, and in About ([#55](https://github.com/n8watkins/scribe/pull/55))
- Copy a diagnostics report from About for bug reports ([#58](https://github.com/n8watkins/scribe/pull/58))

### Fixed

- Keep every Scribe window responsive while a dictation transcribes ([#53](https://github.com/n8watkins/scribe/pull/53))
- Settings saved in one Scribe window are no longer undone by another ([#54](https://github.com/n8watkins/scribe/pull/54))
- Tidier Home cards and plainer wording on Hotkeys, Local AI and Models ([#61](https://github.com/n8watkins/scribe/pull/61))

## 0.9.0 - 2026-10-28

Dictations now paste only into the window you started in, and stay out of Windows clipboard history. New in Settings: choose what happens after dictation (insert, copy only or save only) and how text goes in, including typing it out for apps that block paste. Web pages can no longer reach Scribe's local speech server.

### Fixed

- Align GitHub backup setup guidance
- Clear the Dependabot alerts ([#40](https://github.com/n8watkins/scribe/pull/40))
- Transform Selection only rewrites what you selected, and keeps your clipboard ([#48](https://github.com/n8watkins/scribe/pull/48))
- Clear leftover recordings and old data, and keep settings when one is unreadable ([#47](https://github.com/n8watkins/scribe/pull/47))
- Hotkey conflicts on the Dashboard, expired paste buffer, Stats clipping, MSI smoke hang ([#50](https://github.com/n8watkins/scribe/pull/50))

## 0.8.0 - 2026-07-14

### New

- GitHub backup signs in through Scribe's own GitHub App, with access to only the repo you choose.
- The Sync screen shows whether your backup is working, with a history of each automatic backup.
- Restore transcripts from a Scribe JSON export.
  Scribe checks the whole file and shows what it will add before it changes anything.

### Fixed

- Cancelling GitHub sign-in partway through now stops it cleanly.
- Installing an update only closes Scribe's own processes, never anything else.
- Backup setup matches the permissions the GitHub App asks for.

### Safer

- Every speech model download is checked against its known SHA-256 hash.
- CSV exports can't carry spreadsheet formulas from a transcript into Excel or Sheets.
- The local dictation-state server's access file is readable only by you, and the server limits how much it accepts.
- Vulnerable Rust and npm dependencies were updated.
- Each installer is test-installed on Windows and checked against its published checksums before a release goes out.

## 0.7.0 - 2026-07-09

### New

- Other apps can see when you're dictating: Scribe shares its live state (idle, listening, busy) through a local, token-protected server, so a tool can hold its own sounds or messages while you talk.
- A small `scribe` command-line client and an MCP server read that state, for scripts and AI assistants.
- Scribe also writes its current state to a status file on disk (0.6.1).

### Fixed

- The floating pill can no longer get stuck off-screen after a minimized window or an unplugged monitor.

## 0.6.0 - 2026-06-21

GPU acceleration, and a simpler/faster local-LLM story.

**GPU acceleration (Vulkan)**

- **Whisper now runs on your GPU.** The bundled whisper.cpp is built from source
  with Vulkan, so the large/most-accurate models run *dramatically* faster — on a
  Radeon RX 7800 XT, `large-v3-turbo` went from ~12 s to **~0.75 s** on an 11 s
  clip (**~16× end-to-end, ~88× on the encode**), with identical output. Works on
  any modern NVIDIA/AMD/Intel GPU; falls back to CPU automatically when there's no
  usable GPU, and a GPU failure retries on CPU rather than losing the dictation.
- **On by default** (Auto) — existing installs start using the GPU after updating;
  turn it off (or pin a specific GPU on multi-GPU machines) in **Audio → GPU
  acceleration**, which also shows the detected device. The installer download
  grows only ~7 MB despite the new Vulkan backend (the shaders compress well).
- **Full-precision `large-v3-turbo`** added to the model catalog alongside the
  quantized one (max accuracy, GPU-recommended), plus an **English / Multilingual
  filter** in the model browser.

**Text quality & speed**

- **Silent recordings no longer paste invented text.** A record toggle on/off with
  nothing said now returns empty instead of a Whisper silence-hallucination — the
  model is skipped entirely when no speech is detected.

**Removed**

- **AI dictation cleanup (local LLM) is gone.** It duplicated the deterministic
  filler suppression and added a per-dictation LLM round-trip (a real slowdown) for
  little benefit. Use **Filler suppression** (instant, on-device) instead. The
  local LLM still powers **Notes analysis** and **Selection transform** — both
  on-demand, never in the dictation path.

## 0.5.24 - 2026-06-21

A small frontend-polish patch (the fixes landed just after the 0.5.23 tag, so
they ship here).

- **Toasts no longer leak timers.** Dismissal timers are tracked and cleared on
  unmount, and each timer self-prunes when it fires — no setState-after-unmount.
- **Screen readers announce errors promptly.** Error toasts use `role="alert"`
  (assertive); info/success stay `role="status"`.
- **Honest types.** `RecordingResult` regained the `isTransform` + `disconnected`
  fields, so the `transcribe_recording` round-trip can't silently drop them.

## 0.5.23 - 2026-06-21

A reliability, text-quality, and polish pass.

**Reliability**

- **A mic unplugged mid-recording no longer wedges the app.** A disconnect now
  cleanly stops, keeps whatever was captured before the drop, and recovers —
  instead of sitting on "Recording" until the max-duration timeout. The salvaged
  audio is saved to History but **not** auto-pasted (dead air otherwise pastes
  Whisper's silence hallucinations into the focused app).
- **Corrupt settings can't brick launch.** A bad or half-written settings value
  is backed up and replaced with defaults instead of failing to start, and any
  missing settings field now degrades to its own default rather than resetting
  everything.
- **Useful local logs** — larger and rotated (5 MB × 5), local timestamps, and a
  panic hook so background-thread crashes reach the log. New "Local logs folder"
  and "Failed recordings folder" rows in Data & Privacy.

**Text quality**

- **Pause-aware filler suppression (optional, off by default).** Removes "um",
  "uh", … — but only when there's a real pause around them, so fluent uses ("oh
  no", "like this") are kept. Editable word list and tunable pause threshold;
  runs on the warm transcription server, so there's no speed cost.
- **Fewer Whisper artifacts.** `--suppress-nst` on both transcription paths
  suppresses non-speech tokens (e.g. `(laughs)`, `[Music]`) at the source. (The
  main fix for dead-air junk is the disconnect-salvage no-paste above; there is
  no built-in phrase denylist — use the dictionary replacements for that.)
- **Tunable pause-to-split** for live transcription — fewer stray periods/commas
  when you pause mid-sentence.

**Backup**

- **GitHub notes/transcript backup replaces Google Drive.** Device-flow OAuth to
  a private repo you control; the access token lives in the OS keyring, never in
  settings.

**Polish**

- **Themes** — a calm "Pewter" light theme in place of the bright Daylight, a
  user-defined 5-color custom theme, and contrast fixes applied across every view
  and component state.
- **Toasts** — up to two now stack instead of one clobbering the next; the
  mic-disconnect notice cascade collapses to a single message; error toasts
  linger longer than routine confirmations.

**Dropped**

- Authenticode code signing is no longer being pursued; installers stay unsigned
  (the SmartScreen first-run warning remains).

## 0.5.22 - 2026-06-14

- **Fixed: update checks were tripping GitHub's API rate limit (HTTP 403).** The
  background poll used the GitHub REST API (~60 requests/hour for unauthenticated
  callers), so the 1-minute test cadence + focus checks exhausted the quota — and
  then *every* check, including manual "Check for updates," returned **403**,
  silently disabling update detection (no chip, no auto-install). Detection now
  uses the updater's **`latest.json`** endpoint (a release-CDN file, **not**
  subject to the API rate limit) — the exact source the install already uses, so
  frequent polling works again and detection/install can't disagree.

## 0.5.21 - 2026-06-14

- **Multilingual transcription.** Added multilingual Whisper models
  (tiny/base/small/medium) alongside the English-only ones, a **language picker**
  (~29 languages + Auto-detect), and a **Translate → English** toggle (speak any
  language, get English out). Models are labeled **Multilingual** vs
  **English-only**, with a non-blocking nudge if your chosen language needs a
  multilingual model. English stays the default, so existing setups are
  unchanged. (New multilingual models download over HTTPS without a checksum —
  upstream no longer publishes a usable one.)
- **Light theme.** "Daylight" is back and **properly readable** now — the theme
  palette was finished (contrast-checked across surfaces and text), so it's a
  real light mode. 6 themes total in the Themes view; the 5 dark ones are
  unchanged.

## 0.5.20 - 2026-06-14

Code-review fixes for the 0.5.19 auto-update + themes:
- **Auto-update isn't skipped on a slow startup anymore.** The on-launch
  auto-install now waits for settings to load instead of racing a fixed 5s timer
  (it could be silently skipped if the DB read was slow). Still **launch-only** —
  never installs or closes the app mid-session.
- **No alarming error screen on launch** when the updater package isn't published
  yet — the silent auto path just dismisses and keeps the normal chip.
- **Download watchdog** so the update overlay can't hang forever on a stalled
  download (falls back to a dismissible error).
- **Themes:** pulled the half-broken **Daylight** light theme for now (the 5 dark
  themes are solid; a proper light theme is a follow-up), and added a pre-paint
  theme bootstrap so a non-default theme doesn't flash midnight on launch.

## 0.5.19 - 2026-06-14

- **Seamless, branded auto-update.** New versions now download and install **on
  launch** behind a Scribe-branded "Updating…" screen (logo + progress) instead
  of the Windows installer — silent install, then a relaunch. New **"Install
  updates automatically"** toggle in About; both *check* and *auto-install* are
  **on by default** and can be turned off. Manual install always still works,
  and any failure falls back gracefully (never blocks the app).
- **Color themes.** Pick from 6 themes — **Midnight** (default, identical to
  before), Ocean, Slate, Emerald, Violet, and a light **Daylight** — in the new
  **Themes** view. (The floating pill keeps its own colors for now.)
- **Docs:** added `docs/COMPETITIVE-ANALYSIS.md` (Scribe vs. the field + a
  prioritized gap list) and refreshed the README to the current feature set.

## 0.5.18 - 2026-06-14

- **Simplified the update UI.** The topbar indicator is now a single
  **"Update v0.5.x"** button (dropped the View/dismiss chip). **About → Updates**
  is the one place to act: **Install v0.5.x**, **Check for updates**, and **View
  releases** — the last always available (every release's notes = your
  changelog). Status now reads "You're on an old version — v0.5.x is available"
  (the installed version is shown just above, so the "you have vX" is gone).
- **"Automatically check for updates" toggle** in About (on by default). When
  off, background polling stops but manual "Check for updates" still works.
- Removed the per-version dismiss (it was over-complicated).

## 0.5.17 - 2026-06-14

- **Polling back to 1 minute** while we're actively iterating on the updater, so
  detection is immediate during testing. (Production target is ~6 hours — the
  on-launch and on-focus checks already make a release feel instant.)
- **Dismiss from About, too.** The Updates section now has a **Dismiss** button
  next to Install / View, and shows a "Dismissed — you can still install it here"
  note once dismissed. Dismiss is shared with the topbar chip, so it works from
  either place.

## 0.5.16 - 2026-06-14

- **Update polling dialed back to every 5 minutes** (the 0.5.15 1-minute test
  confirmed polling works) — new releases still surface promptly via the
  on-launch and on-focus checks, without hitting GitHub's rate limit. About's
  live "last checked" line stays.
- **Topbar update chip shows the version** — now reads "Update v0.5.x" (download
  icon) instead of "Update available", so you can tell exactly which version is
  waiting, even if you're several behind.
- **About always reflects an available update.** It shows the
  background-detected update — "You're on an old version — vX is available" —
  without clicking Check, and keeps showing the Install/View options even after
  you dismiss the topbar chip, so installing later is always one stop away.
- **Larger description text** across settings and views for readability.

## 0.5.15 - 2026-06-14

- **Update polling you can watch (test cadence).** The app now polls for new
  releases **every 60 seconds** (was 30 min), and About shows a live
  "Auto-checks every minute · last checked HH:MM:SS" line so you can confirm the
  polling is actually happening. Note: GitHub's unauthenticated API caps at ~60
  checks/hour, so at this rate checks start failing after about an hour — this is
  a temporary **test** cadence we'll dial back.
- **Dismissible update indicator.** The top-right "Update available" chip now has
  a **View** action (opens the release notes) and a **dismiss ✕** — you can
  ignore an update and still install it later from About. A dismissal sticks for
  that version (persists across restarts) until a newer one ships.
- **FAQ:** added entries on the taskbar/Task-Manager **icon cache** and **how
  updates work** (install / dismiss / view).

## 0.5.14 - 2026-06-14

- **Custom window title bar.** The main window now runs without native Windows
  chrome and draws its own slim bar (drag region + minimize / maximize / close),
  so there's no second "Scribe" label in the top-left.
- **Note on the taskbar / Task Manager icon:** it's already the correct Scribe
  logo in the build — a stale icon there is Windows' **icon cache** after
  updating in place, which a clean install (or a reboot) refreshes.

## 0.5.13 - 2026-06-14

- **Update notifications you won't miss.** Scribe now re-checks for a new release
  ~5s after launch, **every 30 minutes** (was 2 hours), **and whenever you
  refocus the window** — and the first time it sees a new version it fires a real
  **OS notification** (even while minimized to the tray), not just the in-app
  topbar button. (A release can only be notified about once CI has finished
  publishing it, so a brand-new version shows up shortly after, not instantly.)
  If the in-app installer ever fails to apply, grab the installer from the latest
  GitHub release directly.
- **Added FAQ.md** — starting with "Can I install custom Whisper models?" (not
  yet — the Models list is a fixed catalog) and "Why didn't I get an update
  notification?".

## 0.5.12 - 2026-06-14

- **AI dictation cleanup.** Optional local-LLM polish of each dictation before
  it's saved/pasted — strips filler ("um/uh/like"), fixes punctuation & casing,
  light formatting — with modes (Standard / Email / Chat / Code / Custom). Off by
  default; **non-blocking with a raw-text fallback**, so a slow or offline LLM
  never stalls or blanks your dictation. Settings → App & output.
- **Selected-text transform — speak (or type) an instruction to rewrite text in
  place.** Highlight text in any app, tap the Transform Selection hotkey
  (Ctrl+Alt+R), say "make this concise" / "translate to Spanish" / "fix grammar"
  (or tap again / pause to finish), and Scribe rewrites the selection where it
  sits. A typed-instruction panel on the Dashboard is the alternative. Uses the
  same local LLM as Notes.
- **Sync: back up everything + export.** "Back up all transcripts" to Google
  Drive is now real (a dated "Scribe Transcripts" folder, separate from notes),
  and you can **export** transcripts to Markdown / CSV / JSON from the Sync view
  (no account needed).
- **Separate auto-pruning for notes.** Notes now have their own retention
  window, independent of transcripts — defaults to **Forever** (notes are
  deliberate saves; you opt in). Data & Privacy → "History & retention" shows the
  transcript and note retentions side by side.

## 0.5.11 - 2026-06-14

- **Fixed: clearing transcript history (and the retention auto-delete) was also
  wiping your notes**, despite the dialog promising notes are safe. Notes are
  now protected: "Clear transcript history" and the automatic retention sweep
  only delete dictation transcripts (+ their audio clips); notes are never
  auto-pruned. The Notes view's "Clear all" now clears notes specifically (new
  `clear_notes`), and the History/Notes "Clear all" uses the on-brand
  confirmation dialog instead of the native popup.

## 0.5.10 - 2026-06-14

- **Real app icon everywhere.** Regenerated all icons from the Scribe mic logo,
  so the installed app's window/taskbar icon is the logo (releases had stale
  icons), and the sidebar brand shows it (no more "S").
- **Google Drive promoted to a first-class "Sync" area.** It's now its own
  sidebar view (out of the Settings tab) with Connection, What to back up, and
  Organize & schedule sections, framed as a backup/export hub. ("Back up all
  transcripts" is marked coming-soon — only note sync is wired up in the backend
  today.)

## 0.5.9 - 2026-06-14

- **Google Drive sync works in released builds again.** Releases were shipping
  placeholder OAuth credentials (the real ones are gitignored); the release
  build now injects them from repo secrets, so Drive sync is configured.
- **In-app visualizer now matches the floating pill** — it uses the pill's exact
  rolling-history engine (each bar is a moment in time scrolling left) instead of
  a flat pulse, with a real **vertical** gradient on the bars (cyan→purple).
- **About:** "What Scribe does" is now a grid of feature cards (not a bullet
  list); removed the headings that repeated each tab's name.
- **Brand:** the sidebar shows the real Scribe icon (bigger) instead of an "S".
- **Updates** are re-checked every 2 hours (not just at launch), so a
  long-running session still surfaces a new release.
- Removed the giant native hover tooltip that popped the full transcript text on
  History/Notes items.

## 0.5.8 - 2026-06-14

Another UI wave (three parallel agents) + perf fixes:

- **Settings no longer re-render the whole app on every toggle.** Saving a
  setting was triggering a full dashboard refetch that re-rendered every view
  and jumped the scroll; it now updates optimistically in place.
- **Visualizer** reworked the way you asked: a symmetric **center→edge** color
  (cyan center, purple edges) with a vertical gradient per bar, smaller, and as
  reactive as the floating pill.
- **History/transcripts:** "See more / See less" now sit in a fixed spot on the
  meta line (no more overlaying the text); 3 lines collapsed, 6 + scroll
  expanded; date on top. Select-all/deselect-all is always visible; "Transcript
  archive" with its icon on the left; **"Clear all" is red**; copy/save icons;
  copying deselects. Fixed the copy scroll-jump and the first-row tooltip
  hiding behind the list.
- **About** is now tabbed (App details / What Scribe does / Setup) with redirect
  buttons; the "Local-first" pill is gone.
- **Settings:** removed the duplicate first-line headings and the "App behavior"
  tab (folded into "App & output"); dropped the experimental type-it-out insert.
- **Data & Privacy:** folder paths with small open + copy-path buttons in an
  accordion.
- **Audio:** "Ready" badge moved to the right of "Input".
- **Models:** Refresh + Open-models-folder moved to the left toolbar.
- **Bigger app brand** (icon + "Scribe") in the sidebar.

## 0.5.7 - 2026-06-14

- **Fixes the "Error opening file for writing … ggml-base.dll" update failure.**
  A whisper-server child process orphaned by a non-graceful exit could keep the
  bundled whisper DLLs locked, so the next install/update failed. The NSIS
  installer now kills any leftover `whisper-server.exe` before writing files
  (pre-install hook), so updates no longer get stuck on a locked file.
- **About:** "Install update" and "View release" are now a matched pair — both
  have icons, the same footprint, and more breathing room between them.

## 0.5.6 - 2026-06-14

UI feedback wave (built by three parallel agents in isolated worktrees):

- **Hotkeys** redesigned: click the bind itself to rebind (no more "Rebind"
  button or "Registered" pill); status now shows *only* failures with the
  reason; bigger, more readable bind + description text; Press/Release sits
  beside the bind; de-duplicated heading; Reset/Refresh moved to a quiet toolbar.
- **Visualizer** (Transcribe/Audio): wider, snappier (asymmetric attack/decay),
  and a multi-color cyan→blue→purple gradient across the bars.
- **History**: inline "…see more" at the end of the snippet, the whole collapsed
  transcript is clickable to expand, and "See less" now scrolls back to the top
  (bug fix); action buttons in two rows; a select-all / deselect-all control.
- **About**: full-width detail rows (no more cramped two-column splits), the
  real on-disk data path with an Open-folder button, a clearer privacy line, a
  feature list, and a Setup checklist.
- **Clear transcript history** now uses an on-brand confirmation dialog instead
  of the native browser popup.

## 0.5.5 - 2026-06-14

- **Audio:** the "Default input device" option (and the input label) now shows
  the *resolved* default device in parens — e.g. "Default input device (FIFINE
  Microphone)" — with the Windows "Microphone (…)" wrapper stripped.
- **Configurable pill background:** a new "Pill background" color in Settings
  controls the floating pill's background (applied with slight translucency over
  the desktop); defaults to the on-brand dark blue.

## 0.5.4 - 2026-06-13

UI declutter / redesign pass (run partly via parallel agents) plus a few new
controls:

- **Chrome declutter:** every page now shows just its name (the long per-page
  subtitles are gone); the "Scribe" wordmark is on-brand blue; removed the
  "Offline ready" sidebar panel; section-panel header icons sit left of titles.
- **Dashboard tiles** are horizontal now — bigger icon, label + value, and a
  redirect arrow; the status tile shows a single status (no duplicate pill); the
  mic name is stripped of the Windows "Microphone (…)" wrapper.
- **Reactive visualizer:** the Transcribe/Audio bars now move with your mic
  level (same `audio://level` stream the pill uses) instead of being static.
- **Settings inputs:** durations are typed millisecond fields with a live
  "≈ Ns" read-out and no spinners; narrower control column; Models "In use" →
  "Active" and its folder button sits next to Refresh.
- **Transcribe** split into "Record" / "Transcribe a file" tabs; the last-buffer
  and file-result areas are height-capped and scroll inside.
- **History/Notes:** entry actions in a 2×2 grid; "see more" sits under the
  snippet; expanded items cap-and-scroll; Notes icon moved left of its heading.
- **New "Discard / Cancel" hotkey** (default `Ctrl+Alt+X`) that cancels the
  current recording.
- **Window:** default size is now `960×680`, with a "Save current size as
  default" button (Data & Privacy) that persists and restores on launch.
- Data & Privacy shows the on-disk data folder path. (Assigning a *custom* data
  folder is groundwork-only for now — the picker is held back until the
  database/models/clips can be safely relocated and Windows-tested.)

## 0.5.3 - 2026-06-13

- **Per-bind press/release trigger.** Toggle Dictation, Paste Last Transcript,
  and Open Dashboard each get an "On press / On release" switch in Hotkeys
  settings — pick which key edge fires the action. Hold-to-Talk is unchanged
  (it is push-to-talk and inherently uses both edges). Defaults preserve today's
  behavior: Toggle on release, Paste and Open Dashboard on press, so existing
  installs see no change until they flip a switch.
- Choosing **press** for Toggle automatically disables the hold-`~`+Q note
  chord (which needs the key held — i.e. release mode). The Toggle hint explains
  this right where you flip the edge, instead of failing silently.

## 0.5.2 - 2026-06-13

- **Paste-last fires on key-press, not on release.** The clipboard paste no
  longer blocks waiting for you to let go of the whole chord (e.g.
  `Ctrl+Alt+Shift+V`) — it synthesizes the held-modifier release itself and
  pastes immediately, so you don't have to release every key. The toggle/tilde
  stays on release by design (it doubles as the hold-`~`+Q note trigger).

## 0.5.1 - 2026-06-13

Multi-agent code-review fixes:

- **Crash fix:** `text_replace` no longer panics on non-ASCII input — the
  matcher was mixing byte offsets from a lowercased copy with the original
  string (e.g. Turkish `İ`); rewritten char-safe.
- **Terminal-safe default paste:** the clipboard-paste path now force-releases
  held modifiers before the synthetic `Ctrl+V` (same backstop the keystroke path
  had), so a held `Ctrl+Alt+V` can't re-fire into terminals; longer post-paste
  settle.
- **Date search:** local-day bounds with an exclusive upper bound (`created_at <
  to`) — fixes UTC-vs-local day shift and a sub-millisecond edge.
- **Dashboard** "Auto-insert" tile now correct for the paste-and-leave mode.
- **Models** row reverts to "not downloaded" correctly after delete (stale
  progress no longer shadows it).
- **History** search no longer double-loads (undebounced) per keystroke.
- Stable Tauri listeners across the Notifications toggle; audio meter resets on
  stop + object-URL leak fixed; History playback error handling; Settings
  deep-link tab resets on exit; removed dead exports.

## 0.5.0 - 2026-06-13

- **Audio view reorganized** into Input / Audio processing / Device health
  sections (compact, no scrolling at the default window).
- **Settings deep-links** — a gear button in Notes and History jumps straight to
  the relevant Settings tab (`openSettings(tab)`); the "Notes analysis" tab is
  now just **Notes**.
- Marks completion of the full UX/architecture rework plan — all 8 workstreams
  (insertion, archive, models, pill, LM-Studio status, dictionary, audio,
  dashboard/refactor).

## 0.4.8 - 2026-06-13

- **Dictionary redesign.** The old "Custom vocabulary" tab is now **Dictionary**,
  with two clearly-separated layers: a **Context hint** (the Whisper priming
  prompt — improves recognition, not find-and-replace) and **Replacements**, a
  deterministic word-boundary, case-insensitive "say X → get Y" table applied to
  every transcript after recognition (e.g. "my email" → your address, fix
  "clawed" → "Claude").

## 0.4.7 - 2026-06-13

- **Local-LLM status.** The Notes-analysis settings tab gets a connection card
  with a **Test connection** button — shows Connected + the server's available
  models, or "Not running" with setup guidance, for the LM Studio / Ollama
  endpoint that powers notes analysis.

## 0.4.6 - 2026-06-13

- **Pill polish.** The floating pill is now a true rounded pill and a bit
  narrower; the waveform **tapers at the edges** (outer bars quieter than the
  center); and the **bar/dot colors are configurable** — normal + note-session
  color pickers in Settings (defaults amber / cyan).

## 0.4.5 - 2026-06-13

- **Models view rework.** Summary header (active model + storage used + open
  folder), a "Browse models" accordion that scrolls internally, and **select
  (downloaded-only radio) cleanly separated from download state** — no more
  duplicated "Selected".
- **Cleaner archive rows.** Dropped the duplicated bold first-line "title" — a
  History/Notes row is now just the transcript text (regular weight) with the
  timestamp/meta underneath, reclaiming the line for actual content.

## 0.4.4 - 2026-06-13

- **Phase 2 — transcript archive.** History/Notes rows now **lead with the
  transcript text** (timestamp + meta secondary) with inline **See more / See
  less**; a per-row **Open in external editor**; **search by date range + sort**
  (newest / oldest / longest); and **multi-select → Combine** → merged preview →
  **Copy** or **Save as new entry**. Backend: `search_transcripts` gained
  `from`/`to`/`sort`, plus `combine_transcripts`, `save_combined_transcript`, and
  `open_transcript_externally` commands.

## 0.4.3 - 2026-06-13

- **"Keep my clipboard" toggle** — the second insertion switch. Together,
  **Auto-insert** × **Keep my clipboard** select the behavior: paste &
  restore / buffer-only / paste & leave-on-clipboard / copy-only. Completes the
  insertion/paste design (auto-insert toggle + clipboard toggle + rebindable
  Paste-last hotkey + full-fidelity restore + Dev keystroke fallback).

## 0.4.2 - 2026-06-13

- **Simplified insertion controls.** Output behavior is now a single
  **"Auto-insert after dictation"** on/off toggle (On = paste when you stop
  talking; Off = save to the buffer, insert with the Paste-last hotkey),
  replacing the old output-mode + paste-method pickers. The keystroke
  "type it out" mode moved to **Developer → Experimental insert**. Clipboard
  status labels are now honest about borrow-and-restore.

## 0.4.1 - 2026-06-13

- **Full-fidelity clipboard restore.** The instant paste (auto-paste *and*
  `Ctrl+Alt+V`) now snapshots and restores the *entire* clipboard — images
  (CF_DIB/CF_DIBV5) and files (CF_HDROP), not just text — so borrowing the
  clipboard for one `Ctrl+V` leaves it exactly as it was. (Raw GDI
  bitmap/metafile handles and delayed-render formats are skipped, but images and
  files also publish a byte-copyable variant that is restored.)

## 0.4.0 - 2026-06-13

- **Insertion overhauled.** Auto-paste *and* Paste-last-transcript (`Ctrl+Alt+V`)
  now do a single **instant clipboard paste that restores your previous
  clipboard** ("Paste instantly"), instead of typing the transcript out
  keystroke-by-keystroke. Existing installs are auto-migrated (defaults v5);
  "Type it out (no clipboard)" remains as an opt-in keystroke fallback.
- **Terminal-safe paste:** held hotkey modifiers are released before the paste,
  so a held `Ctrl+Alt+V` can't scramble terminals.
- **Dev/stable coexistence (Wave 3):** the **Scribe Dev** flavor seeds
  non-conflicting hotkey binds (`Ctrl+Shift+…`) so it no longer fights stable
  Scribe for global shortcuts (the cause of the tilde leaking through to the
  focused app); a **"Load my production defaults"** button switches Dev back to
  your real binds.
- **Dashboard rework:** status tiles wrap without overflow, the real microphone
  name is shown, duplicated status removed, and a **Developer** panel with a
  live window-resolution readout (Settings → Enable developer settings).
- **Internal:** `App.tsx` split into per-view modules; UIA atomic-insert
  experiment evaluated (verdict: partial — kept the keystroke fallback).

## 0.3.0 — baseline

- Prior shipped state at the start of this work: Scribe rebrand, Google Drive
  notes sync, history/stats, model manager, rebindable hotkeys, floating pill.
