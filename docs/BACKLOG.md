# Backlog

Ideas that are written down but not planned to be built, and the work that would wait if macOS and Linux came back.

## Possible later

None of these is decided or scheduled.

- Spoken punctuation and voice-editing commands ("new line", "scratch that").
- Inserting text that is already certain before the dictation stops.
- A short first-run guide.
- Creating the private backup repository for the user: only if the owner approves the extra GitHub administration permission it needs, and how it looks to the user.
- A sturdier clipboard restore on Windows: skip the formats Windows makes up from others and the OLE ones (`crates/scribe-core/src/platform/windows.rs` saves every format held in memory today), and give the restore a hidden owner window, as the paste already has (`clipboard_loan.rs`).

[COMPETITIVE-ANALYSIS.md](COMPETITIVE-ANALYSIS.md) has the background of the first three.

## Known and left alone

- Windows Defender once flagged the unsigned installer of Scribe Dev, which is retired, as `Bearfoos.A!ml`, a guess by its machine learning.
  The owner chose to ignore it; if it ever flags a release, report the file to Microsoft as a false positive.

## If macOS and Linux come back

Both versions are paused (the owner's decision, 2026-12-13).
This list was written on 2026-10-29 and has not been checked against the last macOS and Linux version since, so check each item before starting on it.
What a person checks by hand is in the [testing checklist](install/testing-checklist.md) and, for Wayland, in [Testing Scribe on Wayland](install/linux-wayland-testing.md).

### Automated dictation test on macOS

The macOS runner has a logged-in session with Accessibility already granted, so most of the hands-on checks could run in `macos.yml`.

- Install a virtual audio device (BlackHole, through Homebrew) as the default input, so speech WAV files can be "spoken" into Scribe.
- Start the full app, not only `--self-test-transcribe`, with a throwaway profile, and wait on `status.json`.
- Toggle dictation with the real default hotkey, posted as a `CGEvent`: the transcript lands in a TextEdit document, and the clipboard from before (text, then an image, then a file) comes back.
- Hold to talk: hold `Control+Option+Z` while the WAV plays, then release.
- **Type it out** and copy-only modes.
- Paste guard: after switching apps while recording, the text goes to the app in front at the stop; after switching right after the stop, nothing is pasted and the text stays on the clipboard with the `Cmd+V` message.
- Paste last with the dashboard in front: the app below gets the focus and the text.
- Transform on a TextEdit selection, with a stand-in OpenAI-compatible server on localhost.
- Discard leaves no clip, and silence stops a recording.
- Other targets: Terminal, iTerm, and a Safari text field if it can be automated.
- Screenshots of the main window, the pill, the result toast and the Accessibility row, uploaded for a visual review.
- Update from the previous release and see whether the Accessibility grant still applies; the runner's permissions are special, so the result is a hint, not proof.

A runner cannot show Gatekeeper's first launch after a browser download, the real permission prompts, whether grants survive updates on a normal Mac, real Metal speed, or apps that need a sign-in.

### Automated dictation test on Linux

- In `linux.yml`, run the AppImage under Xvfb (X11) and under a headless Wayland compositor (weston or sway), with a PulseAudio or PipeWire null sink, fed from speech WAV files, as the microphone.
- The same steps as on macOS, with the hotkey sent through XTEST and a small GTK window or `xterm` as the target.
- The Wayland run needs a portal backend in the headless session for the paste.
- Upload screenshots.

### Open work on macOS

- The Accessibility grant and the Keychain access probably stop applying after every update, because ad-hoc signing changes the code signature with each build.
  Confirm it on a real Mac, then choose: leave it documented, detect a stale grant and explain it, or try a free self-signed certificate kept as a CI secret, which gives a stable signature (check that macOS keeps the grant with it).
- Updates: `darwin-aarch64` and `darwin-x86_64` entries in `latest.json`, with a signed `.app.tar.gz`, only after a hands-on test on a real Mac.
- The see-through pill needs `macOSPrivateApi` in `tauri.macos.conf.json`.
- The GPU section cannot show the Metal device, because its probe is for Vulkan on Windows.
- On a Dvorak keyboard, `Cmd+V` and `Cmd+C` are sent as the wrong keys; map them through the active keyboard layout.
- Hold to talk with modifier keys only needs a `CGEventTap` and the Input Monitoring permission.
- Never checked: launch at startup, the notification prompt, and Metal on an Intel Mac.

### Open work on Linux

- Transform on Wayland falls back to the typed panel.
- Updates: a signed AppImage updater file and a `linux-x86_64` entry in `latest.json`, only after pasting and hotkeys are confirmed on real GNOME and KDE desktops.
- Hold to talk with modifier keys only needs a key watcher: X11 raw events (XInput2) work without extra rights, and evdev needs access to the `input` group.
- The note chord (hold the toggle key and tap `Q`) is Windows-only.
- The whisper.cpp build is CPU-only, and the GPU probe is Windows-only; Vulkan would work as on Windows.
- Without a compositor the pill and the toast draw as an opaque rectangle.
- Never checked: launch at startup (an AppImage's path changes when the file moves), Fedora, Arch and older distributions, and GitHub backup with KWallet.
- The dismissed Dependabot alert for `glib` 0.18 (RUSTSEC-2024-0429) comes from Tauri's Linux GTK packages only; look at it again when Tauri moves to gtk-rs 0.20.

## Not planned

### Per-app or per-project custom words

Not planned: keeping a set of custom words for each app or project is too much list management.

The idea was to send a different short set depending on where you dictate, for example:

- VS Code on the n8builds repo (n8builds, Appturnity, Tauri, worktree);
- Slack (teammates' names);
- an email (client names).

Scribe could tell the app from the focused window's process name, and the project from its window title.
It may not generalise anyway, because most people have one vocabulary that one set of 35 to 40 terms covers.
Reconsider only if the custom words budget is regularly full for real users and a held-out test shows that the terms left out to make room are then missed.
