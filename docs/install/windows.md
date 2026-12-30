# Scribe on Windows

Windows 10 and 11, x64.
This is Scribe's main platform: every feature works here, and in-app updates install themselves.

[macOS (paused)](macos.md) · [Linux (paused)](linux.md) · [Testing checklist](testing-checklist.md)

## Install

Download from the [latest release](https://github.com/n8watkins/scribe/releases/latest):

| File | Use it when |
|---|---|
| `Scribe_<version>_x64-setup.exe` | You install Scribe for yourself. Recommended. It installs for your user only, needs no administrator rights, and is what in-app updates install. |
| `Scribe_<version>_x64_en-US.msi` | You deploy Scribe with a management tool. In-app updates are published for the `.exe`, so update an `.msi` install by installing the next `.msi`. |

1. Run the installer.
   Scribe is not Authenticode-signed, so SmartScreen warns about an unrecognized app: click **More info**, then **Run anyway**.
2. `SHA256SUMS.txt` on the release lists a checksum for every file, if you want to check your download (`Get-FileHash <file>` in PowerShell).

## Update

Scribe checks for a new version about five seconds after launch, every six hours and whenever you bring its window back.
When it finds one it shows a notification and an **Update v...** button in the title bar.
With **Install updates automatically** on (**General**, under Updates), the next launch downloads the signed update, installs it behind a Scribe screen and restarts.
You can also use **General → Check for updates**, then **Install v...**.
After two starts in a row that failed, a copy installed with the setup looks for a newer version before it opens and installs it, even with automatic checks and installs off.
If an in-app update ever fails, run the new installer from the latest release over the old version; your settings and history stay.

**Coming from 0.21 or older:** 0.22.0 is Scribe rebuilt as a native Windows app.
It installs over the Scribe you have and keeps your settings, history, notes, words, recordings, models and GitHub sign-in.
The first time it starts it also copies your history and replacements into `%APPDATA%\com.natkins.scribe\before-native`, and removes that copy after 30 days.
To go back, reinstall 0.21.2: [the steps](../BETA.md#going-back-to-the-release).

**An `.msi` install:** after updating to 0.22.0, the old WebView2 data folder (`%LOCALAPPDATA%\com.natkins.scribe\EBWebView`) stays behind.
You can delete it.

## Uninstall

Settings → Apps → Installed apps → Scribe → Uninstall.
Your data stays behind (see below); delete those folders too for a clean removal.

## First run and permissions

Windows asks for no permissions.
Pick your microphone on the **Microphone** page, download a model on **Models & language** (the default is `small.en-q5_1`), then hold `Ctrl+Win` in any app and talk.
If Windows privacy settings block microphone access for desktop apps, turn it on in Settings → Privacy & security → Microphone → "Let desktop apps access your microphone".

## What works

| Feature | Windows |
|---|---|
| Hold-to-talk hotkey | Yes. Default `Ctrl+Win`, a modifier-only chord. |
| Toggle hotkey | Yes. Default `` ` `` on its own, acting on release. |
| Modifier-only chords (such as `Ctrl+Win`) | Yes |
| Save a dictation as a note (tap `Q` while you talk) | Yes, Windows only |
| Paste into the app in front | Yes; terminals get the right paste for a console. Apps running as administrator can't receive it, so the text is copied for you instead. |
| Type it out (Direct Insert) | Yes |
| Clipboard restored after a paste | Yes: text, images and files |
| Transform selected text | Yes |
| GPU transcription | Yes, Vulkan (AMD, NVIDIA and Intel GPUs), set on the **Models & language** page |
| File transcription | Yes: WAV, MP3, FLAC and OGG directly; other formats (video, M4A) need `ffmpeg` on your PATH |
| Tray icon, close to tray | Yes |
| Launch at startup | Yes |
| GitHub backup | Yes; the token is kept in Windows Credential Manager |
| In-app updates | Yes, signed |

## Default hotkeys

| Action | Default |
|---|---|
| Hold to talk | `Ctrl+Win` |
| Toggle dictation | `` ` `` (left of `1`) |
| Save it as a note | tap `Q` while you talk in toggle mode |
| Paste the audio (new Windows app) | tap `A` while you talk in toggle mode |
| Paste last transcript | `Ctrl+Alt+V` |
| Paste last audio | `Ctrl+Alt+A` |
| Paste last note | `Ctrl+Alt+Q` |
| Transform selection | `Ctrl+Alt+R` |
| Discard recording | `Ctrl+Alt+X` |
| Open dashboard | `Ctrl+Alt+F` |

Rebind them on the **Hotkeys** page, which reports conflicts.

Paste last audio and Paste last note can also go without a shortcut: **Clear** on the **Hotkeys** page.
They start without one when you already use those keys in Scribe, or when they type a character on one of your keyboard layouts, as `AltGr+Q` types `@` on a German one.

`Q` and `A` can't be changed.
Each is a switch: tap it again and you get text as usual, or tap the other one to change your mind.
You keep recording until you stop as always, and the pill says what you will get.
While you record, Scribe keeps the plain letters `q` and `a` for this, so the app in front doesn't get them; `Shift+A`, `Ctrl+A` and `Ctrl+Q` still reach it.
`A` stays an ordinary key while **Save audio** (on **Your data**) is off or **After dictation** doesn't paste.
With hold to talk on `Ctrl+Win`, only `A` works: Windows keeps `Ctrl+Win+Q` for Quick Assist, so start a note with `` ` ``.

## Where your data lives

| What | Where |
|---|---|
| Settings, history and notes (`scribe.sqlite3`), audio clips (`clips`) and models (`models`) | `%APPDATA%\com.natkins.scribe` |
| Logs | `%LOCALAPPDATA%\com.natkins.scribe\logs` |
| Local control file for integrations | `%USERPROFILE%\.scribe\control.json` |

**About → Copy diagnostics** collects the version, settings summary and recent log lines for a bug report.

## Known limits

- Scribe can't paste into apps running as administrator, because Windows blocks input from a normal app to an elevated one.
  The text is left on the clipboard: press `Ctrl+V`.
  Run Scribe as administrator too only if you really need this.
- SmartScreen warns on first install, because there is no code-signing certificate.
- After an update the taskbar icon can stay old until Windows refreshes its icon cache; see the [FAQ](../../FAQ.md).

## Troubleshooting

- **Nothing happens on the hotkey:** another app may own it; the **Hotkeys** page shows conflicts.
  Rebind it there.
- **The text arrives on the clipboard instead of in the app:** the app in front changed while Scribe was transcribing, or it runs as administrator.
  Press `Ctrl+V`.
- **An app ignores the paste:** set **Insert method** to **Type it out** on the **Dictation** page.
- **Transcription is slow:** pick a smaller model on **Models & language**, or turn on **Use GPU acceleration** on the **Models & language** page.
- **Anything else:** About → Copy diagnostics, and open an [issue](https://github.com/n8watkins/scribe/issues) with it.
