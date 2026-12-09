# Messages the web view writes itself

This list answers Stage 6 of `docs/NATIVE-PHASE3.md`: "A list of every error message the web view writes itself".
It covers every user-facing error, warning, blocked-reason, empty-state and failure string that the frontend (`app/src/**`) composes, as opposed to text the engine sends in a `CommandError` or an event payload.
Plain labels, help text, loading text, success notices and confirm-dialog bodies are not listed (see "Left out on purpose" at the end).
It is the list the native shell (`native/`) has to match before the web view can be dropped, and it settles the "Error messages shown to the user" row of `docs/PARITY.md`.

How to read the tables:

- "Text" is the exact string. `${...}` marks a value filled in at run time.
- "File:line" is in `app/src/`, as of `main` at the time of writing.
- "Native on main" says whether the same text is in `native/src` or `native/ui`: a `file:line` in `native/`, "partial" with the difference, or "not in native".
- A row marked "engine text" shows a message that the engine sent, with the frontend choosing only the tone and place. The wording lives in Rust, so the native shell shows it the same way once it has a place to show it.

## What the search found, in short

- The native pages on main are Appearance, General (with the Updates card), History and Your data, plus the pill and the update overlay.
  Every other page in the tables below has no native version yet, so its messages are "not in native" by construction.
- The native shell has no toast stack and no app-wide error banner.
  Every toast row below (the App shell table) is therefore "not in native".
- The web view maps 21 error codes to friendlier text in `commandErrorMessage` (`backend.ts:1187`).
  The native shell shows the same Windows texts, word for word (owner decision, 2026-12-09): History, General, Your data, Appearance and the Updates card each have an `error_text` that calls `friendly_message` (`native/src/friendly_error.rs:118`).
  A test reads `backend.ts` and fails if a code or its Windows text differs.
  The one difference is the last resort: an error with no code and no message shows "Something went wrong." (the web view shows "[object Object]").
- Three of the 21 codes (`audio_too_short`, `microphone_permission_denied`, `clipboard_restore_failed`) are never produced by the engine under those names, so their friendly text never shows today.
  They are dead variants of `AppErrorCode` (`crates/scribe-core/src/app_state.rs`).
  The engine sends a `TooShort` recording status (`audio.rs:1475`) or a "Nothing heard" notice (`dictation.rs:34`), the codes `microphone_access_off` and `microphone_blocked` (`mic_check.rs:148`), and a `ClipboardRestoreFailed` output status (`output.rs:699`).
  This was traced through `crates/` and `app/src-tauri/src`.

## Shared: `commandErrorMessage` (`backend.ts`)

Used by almost every page below to turn a failed command into the line it shows.

The order it tries:

| Step | Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- | --- |
| 1 | the friendly text for the error's `code`, if the table below has one | `backend.ts:1190-1194` | any failed command whose code is mapped | yes, `native/src/friendly_error.rs:118` (`friendly_message`), the table `FRIENDLY` from line 18 |
| 2 | the error's `message` | `backend.ts:1196-1198` | no mapped code | yes, `native/src/friendly_error.rs:118`, called from `native/src/pages/history/model.rs:256`, `pages/general/model.rs:30`, `pages/your_data/model.rs:17`, `pages/appearance/model.rs:148`, `update_view.rs:1085` |
| 3 | the error's `code` | `backend.ts:1199-1201` | no message either | yes, same functions |
| 4 | the JavaScript error's message, or `String(error)` | `backend.ts:1204` | the thrown value is not a command error | not in native (every native error is a `CommandError`; with no code and no message it shows "Something went wrong.", `friendly_error.rs:118`) |

The 21 friendly texts (`friendlyCommandErrorMessage`, `backend.ts:1203` onward; the Windows rows are in native at the `friendly_error.rs` line given, the macOS, Linux and other rows are not, because the shell is Windows only):

| Code | Text | File:line | Native on main |
| --- | --- | --- | --- |
| `no_microphone_selected` | Choose a microphone before recording, or switch back to the default input device. | `backend.ts:1212` | yes, `native/src/friendly_error.rs:22` |
| `microphone_permission_denied` (Windows) | Windows denied microphone access. Enable microphone permission for Scribe in Windows privacy settings. | `backend.ts:1215` | yes, `native/src/friendly_error.rs:26` |
| `microphone_permission_denied` (macOS) | macOS denied microphone access. Allow Scribe under System Settings > Privacy & Security > Microphone. | `backend.ts:1217` | not in native (Windows-only shell) |
| `microphone_permission_denied` (Linux) | Microphone access was denied. Allow Scribe to use the microphone in your desktop's privacy or sound settings. | `backend.ts:1219` | not in native (Windows-only shell) |
| `microphone_unavailable` | The selected microphone is unavailable. Reconnect it or choose another input device. | `backend.ts:1222` | yes, `native/src/friendly_error.rs:30` |
| `recording_failed` | Recording failed. Check the selected microphone, then try again. | `backend.ts:1224` | yes, `native/src/friendly_error.rs:34` |
| `recording_not_active` | No recording is currently active. Start a new dictation first. | `backend.ts:1226` | yes, `native/src/friendly_error.rs:38` |
| `recording_not_transcribable` | This recording cannot be transcribed. Record again and let the capture finish normally. | `backend.ts:1228` | yes, `native/src/friendly_error.rs:42` |
| `audio_too_short` | The recording was too short. Hold the hotkey a little longer and try again. | `backend.ts:1230` | yes, `native/src/friendly_error.rs:46` |
| `whisper_model_missing` | The selected speech model is missing. Re-download the model or choose another downloaded model. | `backend.ts:1232` | yes, `native/src/friendly_error.rs:50` |
| `missing_whisper_executable` | The bundled whisper.cpp executable is missing. Install a build that includes resources/bin/${whisperCli}. | `backend.ts:1234` | yes, `native/src/friendly_error.rs:54` |
| `whisper_transcription_failed` | Whisper transcription failed. Try again or choose another model. | `backend.ts:1236` | yes, `native/src/friendly_error.rs:58` |
| `empty_transcript` | Whisper returned an empty transcript. The previous Last Transcript Buffer was preserved. | `backend.ts:1238` | yes, `native/src/friendly_error.rs:62` |
| `model_download_failed` | Model download failed. Check your connection and retry the download. | `backend.ts:1240` | yes, `native/src/friendly_error.rs:66` |
| `model_checksum_mismatch` | The downloaded model failed verification. Delete it and retry the download. | `backend.ts:1242` | yes, `native/src/friendly_error.rs:70` |
| `model_download_in_progress` | That model is already downloading. Wait for it to finish or cancel it first. | `backend.ts:1244` | yes, `native/src/friendly_error.rs:74` |
| `autostart_failed` (Windows) | Windows rejected the startup registration, so Launch at startup was not changed. Try again or check Windows startup settings. | `backend.ts:1247` | yes, `native/src/friendly_error.rs:78` |
| `autostart_failed` (macOS) | macOS rejected the login item, so Launch at startup was not changed. Try again or check Login Items in System Settings. | `backend.ts:1249` | not in native (Windows-only shell) |
| `autostart_failed` (Linux) | Scribe could not write its autostart entry, so Launch at startup was not changed. Check that ~/.config/autostart is writable and try again. | `backend.ts:1251` | not in native (Windows-only shell) |
| `autostart_dev_build` | This is a development build, so Launch at startup was not changed. Install Scribe to use it. | `backend.ts:1254` | yes, `native/src/friendly_error.rs:82` |
| `hotkey_registration_failed` | Could not register the hotkey. Another app may be using it; choose a different shortcut. | `backend.ts:1256` | yes, `native/src/friendly_error.rs:86` |
| `paste_failed` | Paste failed. Focus the target app and try again, or switch paste method in Settings. | `backend.ts:1258` | yes, `native/src/friendly_error.rs:90` |
| `clipboard_restore_failed` | The transcript was pasted, but clipboard restore failed. Check your clipboard contents before continuing. | `backend.ts:1260` | yes, `native/src/friendly_error.rs:94` |
| `app_database_error` | Scribe could not access its local database. Restart the app; if it persists, inspect the app data folder. | `backend.ts:1262` | yes, `native/src/friendly_error.rs:98` |
| `app_data_dir_unavailable` (Windows) | Scribe could not locate its app data folder. Check Windows profile permissions and restart. | `backend.ts:1265` | yes, `native/src/friendly_error.rs:102` |
| `app_data_dir_unavailable` (other) | Scribe could not locate its app data folder. Check the permissions on your home folder and restart. | `backend.ts:1266` | not in native (Windows-only shell) |

`autostart_failed` and `autostart_dev_build` matter for the native General page: the Windows text is the one its "Launch at startup" row would need, and `docs/PARITY.md` already notes that the native tick is refused until the switch.

## Shared components (`components/feedback.tsx`)

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| Could not load backend data | `feedback.tsx:79` | the first data load of the window failed (title of `ErrorPanel`) | not in native |
| The Tauri command layer did not return data. | `feedback.tsx:80` | the same panel, when the error had no message | not in native |
| Retry | `feedback.tsx:84` | button on that panel | not in native |
| Refresh | `feedback.tsx:102` | button on every `InlineError` | yes, `native/ui/pages/history.slint:879` (History only; the other native pages' notices are listed in their own tables) |
| No empty-state text of its own | `feedback.tsx:108` | `EmptyState` only shows what the page passes | the native `InlineNotice` with `NoticeKind.empty` plays this part |

## App shell (`App.tsx`)

Toasts and the page-level error lines.

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| Scribe ${version} is available. Open General to install it. | `App.tsx:394` | a newer version is found and installs inside the app (toast) | partial: `native/src/update_view.rs:1064` has "Scribe v{version} is available. Open General to install it" as the top bar hint, with a "v" and no final period, and there is no toast |
| Scribe ${version} is available. Open General to download it. | `App.tsx:395` | same, for a copy that cannot install itself | partial: same place, "download" |
| Your chosen microphone isn't connected, so Scribe is using ${microphoneName}. | `App.tsx:445` | a recording starts on a fallback microphone (toast, once per episode) | not in native |
| Recording was too short. Hold the hotkey longer and try again. | `App.tsx:465` | a recording ends "too_short" and the engine gave no reason (error toast) | not in native |
| (engine text) the event's `reason` | `App.tsx:464` | the same event, when the engine gave a reason | not in native |
| (engine text) recording error message | `App.tsx:479` | `audio://recording-error`, for example a lost microphone (error toast) | not in native |
| (engine text) paste skipped message | `App.tsx:503` | `scribe:output-completed` with `paste_skipped` (info toast, always shown) | not in native |
| (engine text) dictation save failed message | `App.tsx:510` | `scribe:dictation-save-failed` (error toast) | not in native |
| (engine text) nothing heard message | `App.tsx:525`, `App.tsx:550` | `scribe:dictation-empty`; with a "Transcribe anyway" button when the audio was kept | not in native |
| Still nothing heard in that recording. | `App.tsx:539` | "Transcribe anyway" found no words again (info toast) | not in native |
| (engine text) microphone off message | `App.tsx:566` | `scribe:microphone-off`: muted, blocked, missing, silent or lost (error toast) | not in native |
| (engine text) output failed message | `App.tsx:571` | `scribe:output-failed` (error toast) | not in native |
| Couldn't transform the selection. | `App.tsx:587` | `scribe:selection-transform-failed` with an empty payload (error toast) | not in native |
| Hotkey(s) failed to register: ${hotkey}: ${message}; ... | `App.tsx:608` | `scribe:hotkey-registration-failed` (error toast, always shown) | not in native |
| (commandErrorMessage) | `App.tsx:543` | "Transcribe anyway" failed (error toast) | not in native |
| (commandErrorMessage) | `App.tsx:355`, shown by `ErrorPanel` at `App.tsx:931` | the first data load failed | not in native |
| (commandErrorMessage) | `App.tsx:668`, `684`, `709`, `724`, `747`, `763`, `778`, shown by `InlineError` at `App.tsx:926` | a settings save, copy, paste, clear or similar action on the Home page failed | not in native |
| (engine text) the paste's clipboard restore error | `App.tsx:695` | a paste worked but the clipboard could not be put back | not in native |
| Scribe v${latestVersion} is available. Open General to install it | `App.tsx:883` | tooltip of the top bar update button | yes, `native/src/update_view.rs:1064` |

## Floating pill (`PillApp.tsx`)

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| Check Scribe | `PillApp.tsx:187` | the app is in the Error state and the engine gave no message | yes, `native/src/pill.rs:225`, `pill.rs:526` |
| (engine text) `appState.error.message` | `PillApp.tsx:187` | the app is in the Error state | yes, `native/src/pill.rs:222-225` |

## Home (`views/Dashboard.tsx`, `components/SetupStrip.tsx`, `components/layout.tsx`, `components/transcript.tsx`)

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| Download a model to start dictating | `Dashboard.tsx:120` | no usable speech model (alert banner title) | not in native |
| Transcription needs a local speech model on this device. | `Dashboard.tsx:122` | same banner, body | not in native |
| Saved mic not connected | `Dashboard.tsx:145` | the saved microphone is gone and a fallback is used | not in native |
| One hotkey has no keys from your desktop yet. See Hotkeys. | `Dashboard.tsx:302` | one hotkey is unassigned on a desktop-managed (Wayland portal) system | not in native |
| ${count} hotkeys have no keys from your desktop yet. See Hotkeys. | `Dashboard.tsx:303` | several are unassigned, same system | not in native |
| One hotkey isn't working. Another app may use it. | `Dashboard.tsx:306` | one hotkey failed to register | not in native |
| ${count} hotkeys aren't working. Another app may use them. | `Dashboard.tsx:307` | several failed to register | not in native |
| Your desktop hasn't assigned keys to this yet. | `layout.tsx:105` | tooltip of a failed hotkey row, desktop-managed | not in native |
| Not registered. Another app may already use this shortcut. | `layout.tsx:106` | tooltip of a failed hotkey row | not in native |
| Not registered | `layout.tsx:112` | accessible name of the warning icon on that row | not in native |
| Not set | `layout.tsx:96` | a desktop-managed hotkey with no keys yet | not in native |
| No microphone found | `format.ts:293` | no input device at all (Home microphone card, Microphone page) | not in native |
| Needs attention | `format.ts:323` | status card value when the app state is Error | not in native |
| Too long: Whisper won't see the end. | `SetupStrip.tsx:89` | custom words are over the character limit (chip tooltip) | not in native |
| Parakeet can't take a word list. Replacements still work. | `SetupStrip.tsx:79` | Parakeet is the model (chip tooltip) | not in native |
| Nothing yet | `transcript.tsx:69` | no last transcript | not in native |
| Your last dictation shows up here, ready to paste again. | `transcript.tsx:82` | same card, body | not in native |
| No model recorded | `transcript.tsx:91` | the last transcript has no model name | not in native |

## History (`views/History.tsx`)

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| History is disabled. Existing records remain available until you delete them. | `History.tsx:711` | the "Keep history" setting is off | yes, `native/ui/pages/history.slint:888` |
| No notes yet. Hold ~ and tap Q to dictate one. | `History.tsx:727` | the Notes tab has no entries | yes, `native/src/pages/history/model.rs:416` |
| No local transcript records match this view yet. | `History.tsx:728` | the list is empty with a search, filter or no history | yes, `native/src/pages/history/model.rs:418` |
| Still nothing heard in that recording. | `History.tsx:154` | "Transcribe anyway" found no words again | not in native |
| History is off, so it is not saved there. Paste last has it: "${text}" | `nothingHeard.ts:46` | "Transcribe anyway" worked while History is off (notice, also the toast on Home) | not in native |
| No audio duration | `format.ts:392` | a transcript has no recorded length | yes, `native/src/pages/history/model.rs:120` |
| No model | `format.ts:429` | a transcript has no model name | yes, `native/src/pages/history/model.rs:134` |
| Unknown time | `format.ts:381` | a transcript date cannot be read | not in native |
| (commandErrorMessage) | `History.tsx:249`, `306`, `326`, `368`, `385`, `396`, `452`, `469`, `488`, `515`, `535`, `576` | any History action failed (load, paste, copy, delete, clear, combine, save, GitHub sync), shown by `InlineError` at `History.tsx:705` | yes, `native/src/pages/history/model.rs:256` (through `friendly_message`) and the notice at `native/ui/pages/history.slint:872` |
| (engine text) the paste's clipboard restore error | `History.tsx:302` | a paste worked but the clipboard could not be put back | not in native |
| (commandErrorMessage) | `History.tsx:158` | "Transcribe anyway" failed (notice under the banner) | not in native |

## Transcribe a file (`views/Transcribe.tsx`)

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| (commandErrorMessage) | `Transcribe.tsx:42`, `56`, `69`, shown at `Transcribe.tsx:122-125` | the file could not be transcribed, the text could not be copied (a browser clipboard error, so step 4 of the chain), or the .txt could not be saved | partial: `native/src/pages/transcribe/model.rs:39` (`error_text`), shown by the `InlineNotice` at `native/ui/pages/transcribe.slint:138`. It has today's Windows friendly text for the 6 codes these commands can give (`whisper_model_missing`, `missing_whisper_executable`, `whisper_transcription_failed`, `empty_transcript`, `app_database_error`, `app_data_dir_unavailable`), else the engine's message, else the code. A refused copy says "Could not write the clipboard." and the system's reason, where today's shows the web view's own clipboard error |

## Words (`components/CustomWords.tsx`, `components/Replacements.tsx`)

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| Not used by Parakeet. Kept for Whisper models. Replacements work with every model. | `CustomWords.tsx:46` | Parakeet is the model; the word box is disabled | not in native |
| Over by ${n} characters. Whisper won't see the end. Move words it keeps getting wrong to Replacements. | `CustomWords.tsx:82` | custom words are over 450 characters | not in native |
| ${n} line(s) skipped: ${numbers}. Each needs "heard -> written". | `Replacements.tsx:162-164` | `replacements.txt` has lines that are not `heard -> written` | not in native (the engine logs "Reloaded replacements.txt: ... lines skipped" at `native/src/engine.rs:201`, which is a log line, not a message to the user) |
| ${n} not understood | `Replacements.tsx:308` | the import preview found lines it cannot read | not in native |
| Line ${n}: "${text}" needs "heard -> written". | `Replacements.tsx:313` | the same preview, up to five lines | not in native |
| (commandErrorMessage) | `Replacements.tsx:74`, `86`, `128`, shown at `Replacements.tsx:351` | add, remove or open `replacements.txt` failed | not in native |

## Microphone (`views/Audio.tsx`)

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| Needs attention | `Audio.tsx:195` | the microphone list failed to load (badge) | not in native |
| Your saved microphone isn't connected, so Scribe records with the default microphone instead. | `Audio.tsx:207-211` | the saved microphone is gone; "the first microphone it finds" when there is no default | not in native |
| (commandErrorMessage) | `Audio.tsx:52`, `139`, shown at `Audio.tsx:216` | listing or testing microphones failed | not in native |
| (engine text) recording error message | `Audio.tsx:80` | `audio://recording-error` while the page is open | not in native |
| (commandErrorMessage) | `Audio.tsx:172`, shown at `Audio.tsx:282` | the test clip could not be played back | not in native |
| Off because Auto-stop on silence is off. | `Audio.tsx:332`, `423` | the pause length rows while Auto-stop on silence is off | not in native |
| Off because Live transcription is off. | `Audio.tsx:350`, `368`, `389` | the live-transcription rows while it is off | not in native |
| Off because Split on pause is off. | `Audio.tsx:368` | the pause-before-splitting row while Split on pause is off | not in native |

## Models and language (`views/Models.tsx`, `views/Settings.tsx`, `views/Audio.tsx`)

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| No speech models are available from the local catalog. | `Models.tsx:474` | the catalog loaded empty | not in native |
| No models match this filter. | `Models.tsx:499` | the language filter hides every model | not in native |
| No model selected | `Models.tsx:362` | no model is chosen (Active model card) | not in native |
| Download this model to use it | `Models.tsx:370` | the chosen model is not downloaded | not in native |
| Select a downloaded model below | `Models.tsx:371` | nothing is chosen | not in native |
| You're dictating. A model you pick now is used from your next dictation, and loads in the background when this one is done. | `Models.tsx:351` | a model is picked while a dictation runs | not in native |
| Failed | `format.ts:181` (label for the `failed` status) | a model download failed (badge, with a Retry button at `Models.tsx:641-653`) | not in native |
| (commandErrorMessage) | `Models.tsx:97`, `174`, `276`, shown at `Models.tsx:305` | loading, downloading, selecting or deleting a model failed | not in native |
| Your model only understands English, so this won't take effect. Pick a multilingual one above, such as Small (Multilingual). | `Settings.tsx:120` | "Translate to English" is on with an English-only model | not in native |
| Couldn't check yet. Download a model first. | `Audio.tsx:532` | the GPU probe cannot run without a model | not in native |
| No supported graphics card found, so Scribe uses the processor. | `Audio.tsx:534` | the probe found no usable card | not in native |
| Off because Use GPU acceleration is off. | `Audio.tsx:568` | the graphics card picker while GPU acceleration is off | not in native |
| Off because Remove filler words is off. | `Settings.tsx:169` | the filler pause row while it is off | not in native |

## Dictation settings (`views/Settings.tsx`, `components/OutputSettings.tsx`)

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| Not shown while Show floating pill is off. | `Settings.tsx:210` | the pill display row while the pill is off | not in native |
| You turned this down, so Scribe copies your words and you press Ctrl+V. Allow it and Scribe pastes for you. | `OutputSettings.tsx:67` | the Wayland paste permission was declined (Linux only) | not in native (Windows-only shell) |

## Hotkeys (`views/Hotkeys.tsx`, `components/WaylandShortcuts.tsx`)

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| Not registered. Another app may already use this shortcut. | `Hotkeys.tsx:404` | a hotkey row failed to register | not in native |
| Not set | `Hotkeys.tsx:458` | a desktop-managed hotkey has no keys | not in native |
| (commandErrorMessage) | `Hotkeys.tsx:149`, `178`, shown per row at `Hotkeys.tsx:399-402` | rebinding a hotkey or changing its trigger failed | not in native |
| (commandErrorMessage) | `Hotkeys.tsx:122`, `295`, shown at `Hotkeys.tsx:367` | reading or resetting the hotkey status failed | not in native |
| Your desktop has no global shortcuts portal, so these hotkeys only work while an X11 app is in front. Bind Scribe's command to keys in your desktop's settings to use them everywhere. | `WaylandShortcuts.tsx:137-139` | Linux, X11 on Wayland | not in native (Windows-only shell) |
| Your desktop is asking which keys to use. Answer its dialog to turn these hotkeys on. | `WaylandShortcuts.tsx:155-156` | Linux portal, waiting for the dialog | not in native (Windows-only shell) |
| The desktop's shortcut dialog was cancelled, so these hotkeys are off. | `WaylandShortcuts.tsx:163-164` | Linux portal, dialog declined | not in native (Windows-only shell) |
| (commandErrorMessage) | `WaylandShortcuts.tsx:119`, shown at `WaylandShortcuts.tsx:201` | binding or configuring the portal shortcuts failed | not in native (Windows-only shell) |

## Local AI (`views/Settings.tsx`, `components/TransformSelectionPanel.tsx`)

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| Not running | `Settings.tsx:502` | the connection test found no server (badge) | not in native |
| No local AI server answered at ${endpoint}. Start LM Studio or Ollama, load a model, and make sure its local server is running at the address above (LM Studio uses http://127.0.0.1:1234/v1). ${status.error} | `Settings.tsx:548-553` | the connection test failed; the engine's error is appended when there is one | not in native |
| The server answered but has no model loaded. Load one, for example in LM Studio, so Scribe has something to run. | `Settings.tsx:540` | the server is reachable but lists no models | not in native |
| (commandErrorMessage) | `Settings.tsx:483`, shown at `Settings.tsx:558` | the connection test itself failed | not in native |
| Not used while Use local AI is off. | `Settings.tsx:406`, `421`, `436` | the server address, model and prompt rows while Use local AI is off | not in native |
| (commandErrorMessage) | `TransformSelectionPanel.tsx:35`, shown at `TransformSelectionPanel.tsx:84` and also as an error notice | Transform selection from the page failed | not in native |

## GitHub backup (`views/Sync.tsx`, `lib/syncActivity.ts`)

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| This build isn't configured for GitHub sync. | `Sync.tsx:311` | the build has no GitHub client id | not in native |
| GitHub sign-in cancelled. | `Sync.tsx:171` | the device-code sign-in was cancelled | not in native |
| Set a valid owner/name repository above first. | `Sync.tsx:413`, `430` | both backup toggles while the repository text is not `owner/name` | not in native |
| Choose at least one backup type to run a manual backup. | `Sync.tsx:456` | "Sync now" with both backup toggles off | not in native |
| Set a valid repository | `syncActivity.ts:8` | the readiness line of Backup status | not in native |
| Choose what to back up | `syncActivity.ts:11` | the readiness line, with a valid repository and nothing selected | not in native |
| Nothing selected | `syncActivity.ts:28` | the coverage line with both toggles off | not in native |
| Not run for this repository | `syncActivity.ts:36` | no backup has run for the current repository | not in native |
| ${Automatic or Manual} backup failed ${date} | `syncActivity.ts:45` | the last attempt ended in an error | not in native |
| The last GitHub backup did not complete. | `syncActivity.ts:61` | the last attempt failed and the engine gave no message (it is shown above the Backup status note, or the engine's text is) | not in native |
| (commandErrorMessage) | `Sync.tsx:83`, `91`, `153`, `185`, `202`, `224`, `241`, `265`, shown at `Sync.tsx:578` | status, sign-in, backup, export, preview or restore failed | partial: `native/src/pages/your_data/model.rs:17` (through `friendly_message`) for the export and restore parts; GitHub parts not in native |

## Your data (`views/DataPrivacy.tsx`, `views/Sync.tsx`)

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| Keep history is off: new dictations aren't saved, notes still are. | `DataPrivacy.tsx:129`, `175` | the retention and audio-clip rows while Keep history is off | yes, `native/ui/pages/your_data.slint:91` |
| (commandErrorMessage) | `DataPrivacy.tsx:62`, `94`, `106`, `307`, shown at `DataPrivacy.tsx:193`, `355` | loading, clearing, opening a folder or saving the window size failed | yes, `native/src/pages/your_data/model.rs:17` (through `friendly_message`) |
| No existing transcript ids conflict. | `Sync.tsx:641` | the restore preview found no conflicts | yes, `native/src/pages/your_data/model.rs:41` |
| ${n} existing transcript(s) will be skipped unless replacement is selected. | `Sync.tsx:642` | the restore preview found conflicts | yes, `native/src/pages/your_data/model.rs:44` |
| Review the selected backup before restoring it. | `Sync.tsx:637` | the restore dialog has no preview yet | not in native |
| Skipped ${n} existing transcript(s). | `Sync.tsx:656` | the restore report, when some were skipped | yes, `native/src/pages/your_data/model.rs:69` |

## General: updates (`components/UpdatesPanel.tsx`, `components/UpdateOverlay.tsx`, `lib/updates.ts`)

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| Off because Automatically check for updates is off. | `UpdatesPanel.tsx:220` | the auto-install switch while auto-check is off | yes, `native/src/update_view.rs:1019` |
| This copy was installed with the MSI package, so Scribe doesn't install updates itself. Download the new MSI from the release and run it. | `UpdatesPanel.tsx:251` | the copy came from the MSI | yes, `native/src/update_view.rs:1032` |
| The macOS build is still in testing and doesn't install updates itself yet. Download the new version and drag it into Applications to replace this one. | `UpdatesPanel.tsx:254` | macOS | not in native (Windows-only shell) |
| The Linux build is still in testing and doesn't install updates itself yet. Download the new .deb or AppImage and install it over this one. | `UpdatesPanel.tsx:256` | Linux | not in native (Windows-only shell) |
| (commandErrorMessage) | `UpdatesPanel.tsx:83`, `100` | the update check or the install request failed (status line) | yes, `native/src/update_view.rs:1085` (through `friendly_message`); the last resort is "Something went wrong." where the web view shows "[object Object]" |
| (engine text) the failed activity's message | `UpdatesPanel.tsx:70-71` | a manual install failed (status line) | yes, `native/src/update_view.rs:946-952` |
| Update paused | `UpdateOverlay.tsx:51` | an automatic install failed (full-window overlay title) | yes, `native/src/update_view.rs:669` |
| ${message} You can still install it from General, under Updates. | `updates.ts:160` | the same overlay, body | yes, `native/src/update_view.rs:661` |

## Developer and About (`views/Developer.tsx`, `components/CopyDiagnostics.tsx`)

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| (commandErrorMessage) | `Developer.tsx:54` | "Load production defaults" failed (shown in the same line as the success text) | not in native |
| (commandErrorMessage) | `CopyDiagnostics.tsx:32`, shown at `CopyDiagnostics.tsx:72` | collecting or copying the diagnostics report failed | not in native |

## Search (`components/SettingsSearch.tsx`)

| Text | File:line | When it shows | Native on main |
| --- | --- | --- | --- |
| No setting matches | `SettingsSearch.tsx:126` | the search box has text and no result | yes, `native/ui/frame/search.slint:128` |

## Left out on purpose

- Plain labels, button text, tooltips and descriptions that do not say something failed, is missing, is blocked or is invalid.
- Loading text: "Loading dashboard data from Scribe commands...", "Loading transcript history...", "Loading model catalog...", "Loading hotkey registration status...".
- Success and progress notices: "Transcript ready.", "Model downloaded.", "Selection transformed.", "Recording with ${name}.", "Backed up ${n} item(s) to GitHub.", "Exported to ${path}", "Added ${n}.", "Loaded your production binds. Quit stable Scribe to avoid conflicts.", "Restored ${n} transcript(s).".
- Confirm-dialog bodies (clear history, clear notes, delete a transcript, delete a model, restore a backup) and their "can't be undone" lines.
  They warn about a choice and do not report a failure; they are in `lib/deleteConfirm.ts`, `History.tsx:841-842` and `DataPrivacy.tsx:254`.
- Text that only appears in the web view's tests.
- Strings in `app/src-tauri/src`, which are Rust and shared with the native shell through the engine.

## What was not checked

- Every row was found by reading the source and searching for the text.
  No page was run, so a row may never show in practice, and a string built from pieces in a way the search missed may be absent.
- "Native on main" is a text search of `native/src` and `native/ui` for the same words (with straight and curly apostrophes tried), not a run of the native shell.
  Text that is present but worded a little differently is marked "partial" only where it was found by reading nearby code.
- Which of the 21 friendly codes the engine can actually produce was traced for three codes only (see the top); the other 18 were not traced.
  `empty_transcript` is also the code of two other engine errors (`db.rs:743`, `data_hygiene.rs:325`), so its friendly text is wrong for them in both apps; the fix belongs in the engine.
- The engine's own message texts (`crates/scribe-core/src/error.rs` and the event payloads) are not listed here.
