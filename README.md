# Scribe

Private, local-first dictation for Windows.
Scribe for macOS and Linux is paused (December 2026): Scribe continues on Windows, and the macOS and Linux versions may come back later.
Hold a hotkey, talk, and release to transcribe on your own machine with [whisper.cpp](https://github.com/ggml-org/whisper.cpp) and insert the result wherever your cursor is.
Your audio stays on your PC unless you paste a recording somewhere yourself, and no account is required.
Optional GitHub backup is off by default and uploads text only to a private repository you control: notes and your replacements list (`replacements.txt`) by default and, if enabled, every transcript, but never audio.
Scribe is free and open source under the MIT license.

## What it does

**Dictate anywhere**

- **Push-to-talk:** hold `Ctrl+Win`, speak, and release; the text appears at your cursor.
- **Toggle mode:** tap the `` ` `` key (left of `1`) to start and stop hands-free.
- **Live transcription:** phrases are transcribed in the background while you're still talking, so text is ready the moment you stop.
  You can watch it build up on the pill.
- **Floating pill:** a small always-on-top status pill shows recording/transcribing state even while the app is hidden in the tray, with a live waveform. Drag it anywhere; it remembers its spot. Click it to stop recording. Colors and background are configurable.
- **Paste the audio (new Windows app):** start with the `` ` `` key and tap `A` while you talk. The pill turns green, and when you stop Scribe pastes the recording as a `.wav` file, for AI chats that can listen, instead of the text.
  Tap `A` again for text.
  The transcript is in History as always.
  When the app takes no files, when it is a terminal, or when **Save audio** is off on **Your data**, Scribe types the text and says why.
- **Paste last transcript:** a hotkey re-inserts your most recent dictation anywhere, instantly.
- **Paste the last audio or note again:** `Ctrl+Alt+A` pastes the recording of the last thing you said as a `.wav` file, even if it went out as text or as a note, and `Ctrl+Alt+Q` pastes your last note.
  Where audio can't go, such as a terminal, or when no recording was kept, Scribe pastes the text and says why.
- **Turn a dictation into a note afterwards (new Windows app):** **Make this a note** in **History**, and **Make this a dictation** turns it back.
- **Instant clipboard paste with restore:** insertion borrows the clipboard for a single paste and then puts back what you had copied (text, images, and files).
  When Scribe can't put it back, such as files copied from inside a zip folder, it leaves the clipboard alone and types the text instead.
  When an app ignores the paste, the text stays on the clipboard and a notification says so.
  For apps that block paste, choose **Type it out** on the **Dictation** page and Scribe types the text as keystrokes instead.
- **Pastes where you stop:** the text goes into the window you're in when you stop dictating, even if you started somewhere else.
  If you switch to another window while it finishes, even one of the same app, Scribe doesn't paste; the text stays on the clipboard and a notification says so.

**Make the text better**

- **Selected-text transform:** with the AI tools turned on, highlight text in any app, tap a hotkey, and speak (or type) an instruction such as "make this concise", "translate to Spanish", or "fix grammar".
  Scribe rewrites the selection in place using your local AI server.
- **Dictionary:** a **context hint** that helps Whisper recognize your names and jargon, plus a **replacements** table ("say X → get Y", e.g. "my email" → your address, fix "clawed" → "Claude") applied to every transcript.

**Quick notes**

- **Notes (Windows):** start with the `` ` `` key and tap `Q` while you talk to make it a **note** (blue pill) that's saved to your Notes list instead of pasted, so you can capture a thought without disturbing the focused app.
  Tap `Q` again for text.
- **On-demand analysis:** with the AI tools turned on, run your local AI server over a note (summarize, extract action items, or your own prompt).

**Keep and find your words**

- **History & stats:** searchable transcript history in a local SQLite database: search by text and **date range**, sort newest / oldest / longest, expand entries inline, open in an external editor, and **multi-select → combine** into one merged entry.
- **Separate retention for transcripts and notes:** both are kept **forever** unless you choose a window, and their recordings go sooner than their text.

**Sync, back up, export**

- **GitHub backup (optional, your account):** push dictated notes as dated Markdown, and your replacements list (`replacements.txt`), to a private repository you control, and optionally back up every transcript.
- **Export:** export transcripts to **Markdown / CSV / JSON** locally, with no account needed.

**Stays out of your way**

- **All hotkeys rebindable** from the **Hotkeys** page, with per-bind **press / release** triggers and inline conflict reporting.
- **Model manager:** download and switch between curated Whisper models (tiny to large-v3-turbo) and NVIDIA's Parakeet v3 on the **Models & language** page; they run entirely offline after the one-time download.
- **Parakeet v3:** a second speech engine next to Whisper, fast on a CPU, with punctuation and capitals built in. It understands 25 European languages and detects which one you speak; it has no context hint and no translate task, so Whisper (99 languages) stays the choice for those.
- **Keep the speech model loaded:** on by default, so dictation starts instantly. Turn it off to give the model's memory back between dictations; the Models page shows how much that saves and how much longer the first dictation after a pause takes, measured on your machine. Home, the Models page and the tray show which model is active and whether it is loaded. Only one model is ever in memory, and a loaded model never outlives Scribe, even if Scribe crashes.
- **Auto-updates (Windows):** Scribe checks GitHub for new releases shortly after launch, on refocus, and every six hours, fires an OS notification when one is found, and installs it in-app. The updater artifact is cryptographically signed. Automatic checks can be turned off.
  One exception: after two starts in a row that failed, a copy installed with the setup looks for a newer version before it opens and installs it, even with automatic checks and installs off, so a version that cannot start can be repaired.
  The last macOS and Linux version keeps working as it is but gets no updates for now; it still checks, and offers a new version only when a release has a build for its system again.
- **Beta versions (Windows, opt-in):** turn on "Get beta versions" in General, Updates to get release candidates of the next version before they are final; turn it off to go back to regular releases at the next one that is newer. See [docs/BETA.md](docs/BETA.md).
- **Tray app:** closing the window minimizes to the tray; dictation hotkeys keep working. Quit from the tray icon.

Scribe is built for Windows 10/11 x64 first.
The macOS and Linux builds are paused: their last version keeps working as it is, with no updates for now, and it tells you so the first time you open it.

## Where Scribe runs

| Windows | macOS | Linux |
|---|---|---|
| Native app, built with [Slint](https://slint.dev) | Paused: the last version (Tauri) keeps working, no updates | Paused: the last version (Tauri) keeps working, no updates |

Since 0.22.0 Scribe on Windows is a native app: it no longer needs a web view, so it uses less memory.
On macOS and Linux the last version is the cross-platform (Tauri) app; its code stays in this repository so the two systems can come back.

## Install (for users)

New versions of Scribe are for Windows only for now.
The Windows files are on the [latest release](https://github.com/n8watkins/scribe/releases/latest), and the last macOS and Linux files are on [Scribe 0.21.2](https://github.com/n8watkins/scribe/releases/tag/v0.21.2); `SHA256SUMS.txt` on each lists a checksum for every file.
Each platform has a full guide: install, update and uninstall, permissions, what works there, where your data lives, known limits and troubleshooting.

| Platform | Download | Guide |
|---|---|---|
| Windows 10/11 x64 | `Scribe_<version>_x64-setup.exe` (or the `.msi`) | [Windows](docs/install/windows.md) |
| macOS 13.3+, Apple Silicon and Intel (paused) | [`Scribe-macos-universal.dmg`](https://github.com/n8watkins/scribe/releases/download/v0.21.2/Scribe-macos-universal.dmg) | [macOS](docs/install/macos.md) |
| Linux x86_64 (paused) | [`Scribe-linux-amd64.deb`](https://github.com/n8watkins/scribe/releases/download/v0.21.2/Scribe-linux-amd64.deb) or [`Scribe-linux-x86_64.AppImage`](https://github.com/n8watkins/scribe/releases/download/v0.21.2/Scribe-linux-x86_64.AppImage) | [Linux](docs/install/linux.md) |

- **Windows:** Scribe is not code-signed, so SmartScreen warns on first install: click **More info → Run anyway**.
- **macOS:** Scribe has no Apple Developer ID, so the app is ad-hoc signed and **not notarized**, and macOS blocks the first open.
  On macOS 15 and later, open **System Settings → Privacy & Security** and click **Open Anyway**; on macOS 13 and 14, Control-click Scribe in Applications and choose **Open**.
  If macOS says the app "is damaged", run `xattr -dr com.apple.quarantine /Applications/Scribe.app`.
  Then allow the **Microphone** and turn on **Accessibility** so Scribe can paste.
- **Linux:** `sudo apt install ./Scribe-linux-amd64.deb`, or make the AppImage executable (it needs FUSE 2: `libfuse2t64` on Ubuntu 24.04).
  Hotkeys and pasting work on X11 and on Wayland, where the desktop asks once for permission ([details](docs/install/linux.md#x11-and-wayland)).

### First run (all platforms)

1. Launch Scribe. Open **Models & language** and download a model; `base.en` (~140 MB) is a good start; `small.en` is more accurate and still fast on modern CPUs (the default is `small.en-q5_1`, a quantized balance). Models download once from [Hugging Face](https://huggingface.co/ggerganov/whisper.cpp) and run entirely offline afterward.
2. Open **Microphone**, pick your microphone, and use **Record test** / **Play test** to confirm it hears you.
3. Put your cursor in any app, hold the hold-to-talk hotkey (`Ctrl+Win` on Windows), and talk.

To use selected-text transform or note analysis, run a local OpenAI-compatible LLM server ([LM Studio](https://lmstudio.ai/) or [Ollama](https://ollama.com/)) and point Scribe at it on the **Local AI** page (default `http://127.0.0.1:1234/v1`).
These features are optional and off by default; core dictation needs no LLM.

### Default hotkeys

These are the Windows defaults; macOS uses `Control+Option` and Linux `Ctrl+Alt` combinations instead (see the [macOS](docs/install/macos.md#default-hotkeys) and [Linux](docs/install/linux.md#default-hotkeys) guides).

| Action | Default |
| --- | --- |
| Hold to talk | `Ctrl+Win` (hold) |
| Toggle dictation | `` ` `` (left of `1`) |
| Save it as a note | tap `Q` while you talk in toggle mode |
| Paste the audio (new Windows app) | tap `A` while you talk in toggle mode |
| Paste last transcript | `Ctrl+Alt+V` |
| Paste last audio (Windows) | `Ctrl+Alt+A` |
| Paste last note (Windows) | `Ctrl+Alt+Q` |
| Transform selection | `Ctrl+Alt+R` |
| Discard / cancel recording | `Ctrl+Alt+X` |
| Open dashboard | `Ctrl+Alt+F` |

If a hotkey conflicts with another app, rebind it on the **Hotkeys** page, where conflicts are reported inline. Each non-hold bind can fire on key **press** or **release**.

### Connect an AI assistant (new Windows app)

Claude, Codex and other assistants on your PC can use Scribe while it runs, if you connect them.
Then you can ask things like "what did I dictate this morning?" or "save my last three dictations as a note".

- **An assistant can** search your dictations and notes, save a note, look up your word lists, your numbers and whether Scribe is working, and suggest replacements for words Scribe gets wrong.
- **It cannot** delete or edit anything, record, or paste.
  A replacement it suggests changes nothing until you approve it on the **Words** page, and a note it saves can be undone.
- **You choose what it reads.** Dictations and notes each have **Off**, **Today only** or **Everything**, and a new assistant starts with today only.
  The **Assistants** page lists what each one read and saved.

To connect one, open **Assistants**, click **Add assistant**, choose which one it is and click **Copy setup**.
For Claude Code and Codex, paste the text into a terminal; for Claude Desktop, into its settings file.
Start a new chat, and the page says **Connected**.
If you use Claude Code inside WSL, choose **Claude Code in WSL**.
The text holds a private key, so don't share it.
**Disconnect** stops an assistant at once.

### Privacy

Your audio is recorded and transcribed on your PC, and Scribe never uploads it.
A recording leaves your PC only when you paste it somewhere yourself, such as an AI chat: by tapping `A` while you talk, or with **Copy audio** in History.
By default Scribe keeps the text of dictations and notes until you delete it, and each recording for 30 days so you can play it back.
A Scribe installed before audio had its own time keeps what you had, until you change it: recordings are deleted together with old dictations, and a note's text stays.
**History** shows the space your recordings take, and a delete there can take the audio only and keep the text.
Recordings that no transcript points at any more move to the `clips-set-aside` folder in the data folder, and are deleted after 30 days or with **Clear history**.
**Copy audio** in History makes a copy of the recording for other apps to paste: it is deleted at once when you delete the entry, and when the recording is deleted automatically it goes with the next dictation or start of Scribe, though never within an hour of being copied.
The sound file of a dictation you paste as audio is such a copy too, and is deleted by the same rules.
A copy that another program holds open is deleted at the next of those clean-ups after the program lets go of it.
A copy you renamed, or a file you saved beside it, is yours and stays.
Recordings that fail to transcribe are kept (up to 20) so you can retry them, and are deleted on the same schedule.
The **Your data** page sets how long text and audio are kept, for dictations and for notes, shows the space each takes, and turning off **Save audio** there stops Scribe keeping new recordings once they are transcribed.
Transcripts live in a local SQLite database under `%APPDATA%\com.natkins.scribe\`.
**Your data** can also open the folder, turn history off, or clear history, which deletes every dictation with its audio and the copies **Copy audio** made of it, failed recordings and copies opened in an editor, and keeps your notes.

Scribe also counts how you use it, so that you can see it yourself, on the **Stats** page and as the last six months on **Home** (new Windows app): for each day the words, dictations and time, the hours you dictate in, what was sent, the model, the names of the apps you paste into, how often each replacement was used and how often you press each hotkey.
It never counts what you said, a window title, a file or a web address.
These usage stats stay on this PC: they are not in the GitHub backup or the diagnostics, and all a connected assistant sees of them is how often each hotkey was used.
They stay when history is cleared or expires, and **Your data** deletes them at any time.
Turn off **Keep usage stats** there and nothing more is counted.

Dictated text reaches the app you're typing in through the clipboard.
Scribe restores what you had copied afterwards, and marks the text it borrows the clipboard for so Windows clipboard history and cloud clipboard sync skip it.
The same goes for text it leaves on the clipboard because a paste didn't happen.
For selected-text transform, the app you're in copies the selection itself, so that copy can appear in clipboard history.
Copy buttons and the **Copy only** setting still make a normal copy.

The AI tools (selected-text transform and note analysis) are off by default.
When you turn them on, the selected text or note is sent to the server address you set, which defaults to a local LM Studio server on this PC.
While they are off, Scribe sends nothing to an AI server and the transform hotkey does nothing.

No assistant can read anything until you connect it on the **Assistants** page.
What a connected assistant reads goes to the company behind it, such as Anthropic or OpenAI, like everything else in that chat.
Disconnecting it stops new reading, but does not take back what it already read.

Scribe goes online only to download the models you choose, to check GitHub for updates, and, if you turn them on, for GitHub backup and an AI server that isn't on this PC.
There is no telemetry and no account.

## Building from source

Prerequisites: Windows 10/11 x64, [Rust](https://rustup.rs/) (stable, MSVC toolchain), Node.js 24, the [Tauri v2 prerequisites](https://v2.tauri.app/start/prerequisites/) (Visual Studio Build Tools with the Desktop C++ workload), CMake, Ninja, and the [Vulkan SDK](https://vulkan.lunarg.com/sdk/home#windows) version 1.4.350.0.

1. **Build the reviewed whisper.cpp runtime** from the repository root in a Developer PowerShell for Visual Studio:

   ```powershell
   $src = Join-Path $env:TEMP "scribe-whisper-cpp"
   git clone --depth 1 --branch v1.9.1 https://github.com/ggml-org/whisper.cpp $src
   $actual = (git -C $src rev-parse HEAD).Trim()
   if ($actual -ne "f049fff95a089aa9969deb009cdd4892b3e74916") {
     throw "whisper.cpp commit $actual is not the reviewed commit"
   }
   # Scribe's Parakeet sidecar builds inside the same tree.
   $sidecar = (Resolve-Path "app/sidecar/scribe-parakeet").Path -replace '\\','/'
   Add-Content "$src/examples/CMakeLists.txt" "add_subdirectory(`"$sidecar`" `"`${CMAKE_BINARY_DIR}/scribe-parakeet`")"
   cmake -S $src -B "$src/build" -G Ninja `
     -DCMAKE_BUILD_TYPE=Release `
     -DGGML_VULKAN=ON `
     -DGGML_NATIVE=OFF `
     -DBUILD_SHARED_LIBS=ON `
     -DWHISPER_BUILD_EXAMPLES=ON `
     -DWHISPER_BUILD_TESTS=OFF `
     -DWHISPER_BUILD_SERVER=ON
   cmake --build "$src/build" -j

   $cli = Get-ChildItem "$src/build" -Recurse -Filter whisper-cli.exe | Select-Object -First 1
   if (-not $cli) { throw "whisper-cli.exe was not produced" }
   $bin = Split-Path $cli.FullName
   $dest = "app/src-tauri/resources/bin/windows"
   $needed = @(
     "whisper-cli.exe", "whisper-server.exe", "scribe-parakeet.exe",
     "whisper-vad-speech-segments.exe", "whisper.dll", "parakeet.dll", "ggml.dll",
     "ggml-base.dll", "ggml-cpu.dll", "ggml-vulkan.dll"
   )
   foreach ($name in $needed) {
     $file = Get-ChildItem $bin -Recurse -Filter $name | Select-Object -First 1
     if (-not $file) { throw "Missing $name in the Vulkan build output" }
     Copy-Item $file.FullName $dest
   }
   ```

   This matches the pinned source, Vulkan SDK, CMake options, and runtime file validation in the release workflow.
   It stages exactly these required files:

   ```text
   whisper-cli.exe
   whisper-server.exe
   scribe-parakeet.exe
   whisper-vad-speech-segments.exe
   whisper.dll
   parakeet.dll
   ggml.dll
   ggml-base.dll
   ggml-cpu.dll
   ggml-vulkan.dll
   ```

   `whisper-server.exe` keeps a Whisper model loaded, `whisper-cli.exe` is the fallback path, and `scribe-parakeet.exe` (source in `app/sidecar/scribe-parakeet`) keeps a Parakeet model loaded.
   `whisper-vad-speech-segments.exe` tells whether anyone spoke in a dictation.
   `ggml-vulkan.dll` enables GPU acceleration; CPU fallback remains available through `ggml-cpu.dll`.

2. **Build the native Windows app** from the repository root:

   ```powershell
   $env:SCRIBE_NATIVE_FLAVOR = "stable"
   cargo build --manifest-path native/Cargo.toml --locked --release -p scribe-native
   ```

   Without `SCRIBE_NATIVE_FLAVOR` the build is Scribe Dev.
   A copy you build yourself has no GitHub sign-in, so no GitHub backup, unless `SCRIBE_GITHUB_APP_CLIENT_ID` is set to a GitHub App's client ID when you build ([app/README.md](app/README.md#github-app-configuration)).
   [native/README.md](native/README.md#build-and-test) has the checks and tests.

   Then build `scribe-mcp.exe`, the small program an AI assistant on your PC starts to reach Scribe ([docs/ASSISTANT-ACCESS.md](docs/ASSISTANT-ACCESS.md)):

   ```powershell
   ./native/installer/build-mcp.ps1
   ```

3. **Package it as a setup:** `native/installer/stage.ps1` lays out a folder, and the Tauri command-line tool, used here only as a packager, makes the installers from it:

   ```powershell
   npm --prefix app ci --ignore-scripts
   $repo = (Get-Location).Path
   $version = (Get-Content app/src-tauri/tauri.conf.json -Raw | ConvertFrom-Json).version
   # stage.ps1 empties this folder first.
   $out = Join-Path $env:TEMP "scribe-native-bundle"
   ./native/installer/stage.ps1 -Repo $repo -Exe native/target/release/scribe-native.exe -Mcp target/scribe-mcp/release/scribe-mcp.exe -Resources app/src-tauri/resources -Version $version -Out $out
   Push-Location $out
   node "$repo/app/node_modules/@tauri-apps/cli/tauri.js" bundle --bundles nsis,msi --no-sign
   Pop-Location
   ```

   The installers land in `target/release/bundle/nsis/` and `bundle/msi/` in that folder.

**The Tauri app** is the code of the paused macOS and Linux versions, and it still builds on Windows.
After step 1:

```powershell
cd app
npm install
npm run tauri build
```

Its installers land in `target/release/bundle/nsis/` (and `bundle/msi/`) at the repository root, and `npm run tauri dev` gives hot reload.

The Tauri app and the engine are a Cargo workspace: the Tauri shell in `app/src-tauri` (windows, tray, plugins, the commands the windows invoke) and the engine in `crates/scribe-core` (everything else), which the native app in `native/` uses too.
[docs/CORE-SPLIT.md](docs/CORE-SPLIT.md) explains how the engine is being separated from Tauri.
`cargo test --workspace` at the repository root runs the backend tests. Most of the audio, hotkey and paste code is `#[cfg(windows)]`-gated, so compiling on other hosts proves little about the Windows build.

The [documentation index](docs/README.md) separates current operating guidance from historical plans and reports.

## Roadmap / known gaps

- **Custom models:** you download from a curated catalog (English-only and multilingual Whisper models); pointing Scribe at an arbitrary local `ggml` `.bin` isn't supported in the UI yet.
- Transcript search uses SQL `LIKE`; fine for thousands of entries, not millions.

Contributions and issue reports are welcome.

## Built with

Scribe for Windows is built with [Slint](https://slint.dev), used under the Slint Royalty-free Desktop, Mobile, and Web Applications License v2.0.
The paused macOS and Linux versions are built with [Tauri](https://tauri.app).

<a href="https://slint.dev">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/slint/MadeWithSlint-logo-dark.svg">
    <img src="docs/media/slint/MadeWithSlint-logo-light.svg" alt="#MadeWithSlint" width="160">
  </picture>
</a>

## License

[MIT](LICENSE)

### Speech models

Scribe downloads models only when you ask, and each keeps its own license.

- Whisper models by OpenAI, MIT license, in ggml format from [ggerganov/whisper.cpp](https://huggingface.co/ggerganov/whisper.cpp).
- [Parakeet TDT 0.6B v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) by NVIDIA, licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Scribe uses the q8_0 GGUF conversion from [ggml-org/parakeet-GGUF](https://huggingface.co/ggml-org/parakeet-GGUF): converted to ggml format and quantized to 8 bits, otherwise unchanged.

Scribe ships one model of its own: the [Silero VAD](https://github.com/snakers4/silero-vad) v5.1.2 voice detector (MIT, Copyright (c) 2020-present Silero Team), in ggml form from [ggml-org/whisper-vad](https://huggingface.co/ggml-org/whisper-vad), which tells whether anyone spoke in a dictation.
Its license notice ships beside it ([`app/src-tauri/resources/models/README.md`](app/src-tauri/resources/models/README.md)).

## Release integrity

Scribe's Windows executables and installers are intentionally not Authenticode-signed, so Windows SmartScreen can show an unrecognized-app warning on first install.
Authenticode code signing is not on the roadmap.
This is separate from update signing: update metadata and updater artifacts are cryptographically signed so the installed app can reject tampered updates.
The macOS app and its bundled whisper.cpp binaries are ad-hoc signed but not notarized, because Scribe has no Apple Developer ID; see the [macOS guide](docs/install/macos.md) for how to open it.
The Linux AppImage and `.deb` are not signed.
Release automation also publishes SHA-256 checksums for every file and a software bill of materials.
Before anything is published it installs both Windows installers (NSIS and MSI) on a fresh runner, launches the app and transcribes a speech clip with the bundled whisper.cpp.
New versions and updates are Windows only: macOS and Linux are paused, and their last files, on Scribe 0.21.2, were tested the same way.
