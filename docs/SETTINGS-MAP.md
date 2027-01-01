# Settings map

Every Scribe setting: what it connects to, which speech engine it applies to, what happens when it is off or can't apply, and how it affects other settings.
Field names are the ones in `AppSettings` (`app/src/backend.ts`, `crates/scribe-core/src/settings.rs`).
"UI label" says how the app explains a setting that another one turns off or makes pointless; the tests for those labels are in `app/src/components/settingsLabels.test.tsx`.

## How a dictation flows

1. A hotkey, the tray or Start begins a recording from the microphone (`selectedMicId`).
2. The dictation pins the speech model selected at that moment (`selectedModelId`, see `crates/scribe-core/src/session_model.rs`), and keeps it for every live segment and the final text.
3. With live transcription on, phrases are transcribed while you talk; otherwise the whole recording is transcribed when you stop.
4. Whisper gets custom words as its prompt; Parakeet gets none.
5. Filler removal runs on the engine's timed words.
6. Replacements run on the finished text.
7. The text is inserted, copied or only saved (`outputMode`, `pasteMethod`), then saved to history (`historyEnabled`).

## Speech engine and model

### Model (`selectedModelId`)

- Connects to: the engine (Whisper or Parakeet, from the model catalog), the resident engine process, Home's Model card and setup row.
- Engine: chooses it.
- Off or unavailable: with no downloaded model, dictation can't start and Home shows "Download a model to start dictating".
- Implications:
  - Changing it during a dictation applies from the next dictation; the new model loads in the background afterwards when it is kept loaded.
  - Parakeet ignores custom words, language and translate.
  - English-only Whisper models (`.en`) ignore any language other than English.
- UI label: Models says "used from your next dictation" while you dictate. Words says "Not used by Parakeet" with a Change model link.

### Language (`language`) and Translate to English (`translateToEnglish`)

- Connects to: whisper-server and whisper-cli launch arguments.
- Engine: Whisper only. Parakeet detects which of its 25 languages you speak.
- Off or unavailable: with Parakeet the Language row shows "Detected" and Translate is hidden.
- Implications: anything but English, auto-detect, and translate need a multilingual Whisper model; an English-only model ignores them.
- UI label: "Your model only understands English, so this won't take effect" under Language and Translate when the model is English-only.

### GPU acceleration (`gpuAcceleration`) and Graphics card (`gpuDeviceIndex`)

- Connects to: the engine launch (`--no-gpu` when off) and the Vulkan device it may use (`GGML_VK_VISIBLE_DEVICES`).
- Engine: both.
  - Whisper's speedup is measured: Large v3 Turbo on an RX 7800 XT went from 11 s to 0.1 to 0.7 s for an 11 s clip.
  - Parakeet's is not measured yet.
- Off or unavailable:
  - Off, everything runs on the processor.
  - With no usable card, Scribe falls back to the processor by itself.
- Implications:
  - Changing either restarts the loaded engine.
  - The graphics card choice does nothing while GPU acceleration is off.
  - Large models are too slow for live dictation without a card.
- UI label: "Off because Use GPU acceleration is off" under Graphics card. Home's setup row flags GPU Off in amber with Turn on when a card is available.

### Keep the speech model loaded (`keepWhisperLoaded`, `keepParakeetLoaded`)

- Connects to: the resident engine process and its memory.
- Engine: one switch per engine, and the Models page shows the one for the engine in use.
- Off or unavailable:
  - Off, the model loads at the start of each dictation and unloads after an idle spell (Unload the model after).
  - Whisper can't stay loaded on macOS and Linux; it runs once per dictation there.
- Implications:
  - On, dictation starts at once and the memory stays in use.
  - Off, memory is freed and the first dictation after a pause is slower (base.en loads in about 0.5 s on the owner's PC, small.en in about 1 s).
- UI label: the Models page shows the measured memory and load time.
  RAM, graphics card memory and, behind More, Windows' commit are named apart and never added up.
  With Whisper Small on the owner's RX 7800 XT that is about 86 MB of RAM, 815 MB of graphics memory and 1.2 GB of commit (2026-12-07).
  On macOS and Linux it says Whisper loads for each dictation.

### Unload the model after (`unloadModelAfterMinutes`)

- Connects to: the speech engine watchdog in `whisper_server.rs`.
- Engine: one choice for both engines: 1 (the default, the only delay before this setting existed), 5 or 15 minutes.
- Off or unavailable:
  - Shown only while Keep the speech model loaded is off for the engine in use, and not where the engine loads for each dictation.
- Implications:
  - Longer keeps a burst of dictations instant at the cost of holding the memory for that long after the last one.
- UI label: a dropdown under Keep the speech model loaded on the Models page.

## Words

### Custom words (`vocabularyPrompt`)

- Connects to: Whisper's prompt (`--prompt` on the command line, `prompt` on the server), through `crates/scribe-core/src/prompt_budget.rs`.
- Engine: Whisper only. Parakeet has no prompt or hotword support.
- Off or unavailable:
  - Empty, there is no prompt.
  - With Parakeet the words are kept but not used.
- Implications:
  - whisper.cpp reads at most 223 prompt tokens.
  - The UI limit is 450 characters, at most about 155 tokens on measured hints.
  - Scribe trims a longer hint by tokens and keeps its front.
  - Live transcription's context shares the same 223 tokens and gets only the room the words leave.
  - The words are carried into every 30 s window of a long recording.
  - A sentence works better than a comma list, which makes Whisper write in list style.
- UI label: "Not used by Parakeet" with a Change model link. A red counter and "Over by N characters" when too long. Home shows "Not used" with Parakeet.

### Replacements (`replacements.txt`)

- Connects to:
  - the finished text of every dictation, after filler removal;
  - the file `replacements.txt` in the data folder, which is the source of truth (`crates/scribe-core/src/replacements_file.rs`).
- Engine: both. They are the only lever for your words with Parakeet.
- Off or unavailable:
  - An empty file changes nothing.
  - Lines that aren't `heard -> written` are skipped and reported by line number.
- Implications:
  - No limit.
  - Matching is case-insensitive on whole words, longer phrases first.
  - Only add real mishearings; spacing and case variants read fine as they are.
  - File transcription doesn't apply them.
  - Edits in any editor are picked up within about 2 s.
  - App writes are atomic and only add or remove their own lines.
  - The list that settings kept before 0.15.1 (`textReplacements`) is moved into the file once and kept as a backup; the setting is no longer read.
  - With GitHub backup on, the file is backed up with the notes as `scribe/replacements.txt` when it changes.
- Format: `docs/REPLACEMENTS.md`; the Format link in the app opens a short summary with an example and links to it.
- UI label:
  - "No limit, and they work with every model".
  - "N lines skipped: ..." for unreadable lines.

### Remove filler words (`fillerSuppressionEnabled`), Filler words (`fillerWords`), Pause before removing (`fillerPauseThresholdMs`)

- Connects to: the engine's timed words (Whisper's JSON with word times, Parakeet's word list).
- Engine: both.
- Off or unavailable: off, the words list and the pause do nothing.
- Implications:
  - It runs before replacements, so a replacement never sees a removed filler.
  - A word only goes when you paused around it.
- UI label: "Off because Remove filler words is off" under the pause.

## Microphone and recording

### Microphone (`selectedMicId`)

- Connects to: the recording input.
- Engine: both.
- Off or unavailable: when the saved microphone isn't connected, Scribe records from the system default, else the first input.
- Implications: Home and the Microphone page show the device actually used.
- UI label: "Saved mic not connected" on Home's Microphone card. The Microphone page explains the fallback.

### Silence trim (`silenceTrimEnabled`)

- Connects to: the recording before transcription.
- Engine: both.
- Off or unavailable: off, leading and trailing quiet is kept.

### Auto-stop on silence (`silenceAutoStopEnabled`), Auto-stop pause (`silenceAutoStopMs`), Silence stops any recording after (`maxRecordingMs`)

- Connects to: hands-free recordings (toggle, tray, Start) and, past `maxRecordingMs`, hold-to-talk too.
- Engine: both.
- Off or unavailable: off, the pause length and the hold-to-talk limit do nothing.
- UI label: "Off because Auto-stop on silence is off" under both.

### Shortest recording (`minRecordingMs`) and Hard stop (`recordingCeilingMs`)

- Connects to: every recording.
- Engine: both.
- Implications: the hard stop keeps the text.

### Live transcription (`incrementalTranscriptionEnabled`), Split on pause (`segmentPauseEnabled`), Pause before splitting (`segmentPauseMs`), Longest phrase (`segmentMaxMs`)

- Connects to: phrase-by-phrase transcription while you talk (`crates/scribe-core/src/incremental.rs`).
- Engine:
  - Both.
  - Whisper also gets the last 200 characters already said as context, inside the custom words budget.
  - Parakeet gets no context.
- Off or unavailable:
  - Off, the whole recording is transcribed at stop, and the three phrase settings do nothing.
  - Split on pause off makes its pause length do nothing.
- Implications:
  - Phrases are cut at 25 s at most, which keeps Whisper inside one 30 s window.
  - Each Whisper phrase costs a full window of work, so live transcription trades some processor time for text that is ready when you stop.
- UI label:
  - "Off because Live transcription is off" under the three phrase settings.
  - "Off because Split on pause is off" under its pause.
  - Home's setup row flags Live transcription Off with Turn on.

### All-day listening is set up (`listeningSetUp`)

- Connects to: the all-day listening engine (`crates/scribe-core/src/ambient/`), which the native app opens at start when this is on.
- Off by default.
  Only the end of the setup on the Listening page turns it on, after "Everyone I record will know and agree first" was ticked (`Listening::finish_setup`).
  Leaving the setup before its end stores nothing.
- Off, and with "Ask to record calls" (`callsAsk`, below) off too, the engine stays closed: no folder, database, thread or microphone comes from it, and there is no mark, no question, and no change to the tray icon or its menu.
  Only the Timeline and Listening pages, the two hotkeys below and their rows on Hotkeys are there.
- Implications:
  - Listening uses the model that is loaded for dictation. It never loads another one, and it never keeps one loaded longer than "Unload the model after" says.
    With "Keep the speech model loaded" off, the text waits for the next dictation, and the Listening page says so.
  - It uses the microphone chosen for dictation (`selectedMicId`) or one of its own (`listeningMicId`), through a stream of its own.
    When Windows chooses (`selectedMicId` is `null`), it takes a new default microphone at once.
  - While the engine is open, Windows tells it of the lock, other users, sleep, the screen and the default microphone (`ambient/pc.rs`, `platform/windows/pc_state.rs`).
    A locked PC, another user and sleep close the microphone; when that is over it opens again only if listening was on, so Paused stays paused.
    The screen going off pauses nothing by itself, but Scribe asks whether anybody is still there (`listeningAsksWhenAway`, below).
  - Another app that has the microphone closes it too, until everyone agreed or the app is done (`ambient/calls.rs`, `platform/windows/mic_users.rs`).
    What was heard since the app opened it is erased unless everyone agreed.
    Scribe's own dictation is never such an app.
  - "Pause for a guest" closes it until everyone said yes, also over a restart.
- The setup's room test hears one sentence with the microphone listening will use (`ambient/room_test.rs`).
  Its text is only shown, and its sound is thrown away: neither is kept or logged.
  With a Whisper model the sound stays in memory.
  The Parakeet model gets it in a temporary file, which is removed as soon as the text is there.
- "Delete all" on the Listening page closes the engine and deletes its folder, text and audio.
  It turns listening off.
  History, the settings and the finished setup stay.
- The old Tauri app never opens it.

### Start listening when Scribe starts (`listeningStartsWithScribe`)

- Connects to: the start of the all-day listening engine.
- On by default, on the Listening page.
- On: listening goes on after a restart if it was on.
- Off: it stays off after a restart until the user turns it on.
- A pause of the user's own stays over a restart either way.

### The microphone of all-day listening (`listeningMicId`)

- Connects to: the stream of all-day listening, never dictation's.
- `null` by default: "Same as dictation", which follows `selectedMicId`.
  Otherwise a microphone's id, in the form of `selectedMicId`.
- While the chosen one isn't connected, Scribe uses the default microphone, and the page says so.
- A change works at once.

### Sound when the microphone opens (`listeningOpenSound`)

- Connects to: the moment the engine opens the microphone, on its own or by the user.
- On by default, on the Listening page.
- It is for the people in the room, so it does not follow the switch of dictation's sounds (`soundsEnabled`).

### Save audio (`listeningSavesAudio`) and Keep text and audio (`listeningKeepDays`)

- Connects to: the folder of all-day listening, never History's clips or timers.
- Both are on the Listening page and in the setup.
- Save audio is on by default.
  Off, each recording is deleted once its text exists, and those from before go too.
- Keep text and audio is "Forever" by default (`null`), or 30 days (`30`).
  With 30 days, older text and audio go at once and every day from then on.
- After the setup, turning audio off and choosing 30 days ask first, because they delete what is there.

### Show the listening mark (`showListeningMark`), its place (`listeningMarkX`, `listeningMarkY`)

- Connects to: the mark on the screen (`native/src/mark_window.rs`).
- On by default, on the Listening page.
- Off or unavailable: without listening set up there is no mark, whatever this says.
  Off hides only the mark on the screen; the tray icon's own mark and words stay.
  So does the card with a question (`native/src/question_window.rs`): it then stands where the mark would be. There is no setting that turns the questions off.
- Implications:
  - The place is where the user dragged the mark, in physical pixels; without one it is left of the pill's own first place.
  - A monitor that is gone loses nothing: the mark goes back to its saved place once the monitor is there again.

### All-day listening asks when you're away (`listeningAsksWhenAway`)

- Connects to: the away rule of the all-day listening engine (`crates/scribe-ambient/src/still_there.rs`).
- On by default: "When I'm not using the PC" on the Listening page, with "Ask, then pause" (on) and "Keep listening" (off).
  Like everything of all-day listening it does nothing until the pages exist.
- On:
  - After 20 minutes without keyboard or mouse, or when the screen goes off, Scribe asks whether anybody is still there.
    Without an answer in 2 minutes the microphone closes, and the next key or mouse movement opens it again if listening was on.
  - The question is on the Timeline and on a card on the screen, which says when Scribe pauses if nobody answers.
    A full-screen app is never covered by it.
  - A key, the mouse, a dictation or a button in Scribe is an answer.
    Saying exactly "keep listening" is one too, three times in a row at most; it needs the speech model that is loaded for dictation.
  - A game controller and a video that plays are not counted as using the PC.
  - "Don't ask if I'm still here" and a call everyone agreed to hold the question back.
  - What nobody confirmed is labeled "Not at the PC" on the Timeline.
  - Scribe asks Windows for the time of the last input, and only when somebody may have to be asked, while a question waits, or while the user is away.
- Off: listening rests only while the PC is locked, another user is at it, or it sleeps.
  Nothing is asked, and Windows is never asked for the last input.
- A change works at once, also while a question waits.

### Ask to record calls (`callsAsk`)

- Connects to: the recording of PC calls, which is done by the engine of all-day listening ([`CALLS.md`](CALLS.md)).
- Off by default, for new and existing installs.
  It is on the native app's Listening page, under "Calls".
  In the Tauri app, which has no screens for it, it does nothing (`Host::records_calls`).
- It needs no setup of all-day listening, and turning it on turns no listening on.
- On: when another app has taken the microphone, Scribe asks whether to record that call, every time.
  Nothing is heard or saved before the yes.
- While a call is recorded, the red mark is on the screen, also with "Show the listening mark" (`showListeningMark`) off.
- On without listening: the engine is open and reads Windows' list of which apps have the microphone, and the state of the PC (locked, asleep).
  No microphone is open.
- Off: a call that is being recorded ends at once, and what was recorded stays.
  With listening on, a call is asked about with its two old answers.
- The Keep settings above (`listeningKeepDays`, `listeningSavesAudio`) count for calls too, also while this is off and listening is not set up.
- The microphone of a call is that of all-day listening (`listeningMicId`), which is dictation's unless another was chosen.

### Delete the Timeline's copy with a History entry (`deleteFromTimelineToo`)

- Connects to: the delete questions on the native History page (`native/src/pages/history/space.rs`) and the Timeline's store (`crates/scribe-core/src/ambient/copies.rs`).
- Values: `ask` (the default), `never` and `always`.
  It is "When I delete in History" on the Listening page.
  Like everything of all-day listening it does nothing until the pages exist and listening is set up: until then History asks as it always did.
- `ask`: when the Timeline has a copy of what is deleted, the question shows a box, "Also delete it from the Timeline", which is not ticked.
- `always`: the copy goes too, and the question says so.
- `never`: the copy stays, and nothing is asked.
- Implications:
  - It decides only about a delete of the whole entry, one or several, on the History page.
    Deleting only the audio leaves the Timeline's own audio with every value, and the question says that it is still there.
  - Clear all, Your data's deletes, History's timers and the old Tauri app never touch the Timeline.
  - The copy is erased for good, at once.
    When that fails the entry is gone from History all the same, and History says that the Timeline still has its copy.
  - Conversations and notes made from them are no copies: neither goes with the other.

### All-day listening and Delete the last 10 minutes (`hotkeys.toggleListening`, `hotkeys.deleteLastMinutes`)

- Connects to: the all-day listening engine.
- Only the native app has them; the old Tauri app neither lists nor registers them.
  They are registered with Windows only once listening is set up, from the moment the setup is finished, and let go of when it is no longer set up.
  Before that other apps get these keys.
  Hotkeys lists both all the same, with "Works once all-day listening is set up", and they can be changed and cleared there.
  One that another app holds when the setup is finished shows on Hotkeys like any other key that can't be registered.
- Values: as for Paste last audio and Paste last note below, and given in the same way: `Ctrl+Alt+L` and `Ctrl+Alt+Backspace` (Scribe Dev: with Shift).
- The first turns listening on and off, during a dictation too, and never touches the dictation.
  While the guest check waits it turns nothing on, and brings the question back on the screen.
- The second deletes nothing by itself: it opens Scribe on the Timeline with "Delete the last 10 minutes?".
  The minutes count back from the moment the key was pressed.
  With nothing to delete the question says so and has one button, "Close", until something is said.
- Neither counts on Stats.

## Dictation output

### After dictation (`outputMode`) and Insert method (`pasteMethod`)

- Connects to: the app you dictate into, and the clipboard.
- Engine: both.
- Off or unavailable:
  - Insert method only applies to Insert at cursor, and is hidden otherwise.
  - Notes are never inserted.
  - On macOS and Wayland, pasting needs a permission; until it's granted the text is copied instead.
- UI label: the permission row explains it, and Home's After dictation card names the method in use.

### Paste last audio and Paste last note (`hotkeys.pasteLastAudio`, `hotkeys.pasteLastNote`)

- Connects to: History, the recordings folder, the app in front and the clipboard.
- Values: a shortcut, `""` for none, or missing (`null`) while Scribe has not decided yet.
  - The first start that has them gives `Ctrl+Alt+A` and `Ctrl+Alt+Q` (Scribe Dev: with Shift), and so does Reset to defaults.
  - One stays without a shortcut when another action has those keys, or when they type a character on one of the keyboard layouts installed then: Windows reads AltGr as Ctrl+Alt, so AltGr+Q ("@" on a German keyboard) would stop typing.
    The other `Ctrl+Alt` defaults are not checked this way, and a layout added later is not either.
  - It is decided once and saved, so a cleared shortcut stays cleared.
  - macOS and Linux have both without a shortcut.
- A key another program holds is shown on Hotkeys only, with no notice at the start.
- Paste last audio pastes the recording of the last thing recorded, a dictation or a note, however it went out then.
  It pastes the text instead, and says why, in a terminal, in an app that takes no files, and when no recording is kept: Save audio was off, or its "Keep for" time or the user deleted it.
- Paste last note pastes the newest note taken on this PC, as text; a note an assistant saved is not meant.
- Paste last transcript (`Ctrl+Alt+V`) is as it was: the last dictation, never a note.
- After a restart all three work from what is stored.
- With Keep history off: the last dictation is still kept for Paste last transcript, with its recording while Save audio is on, and Paste last audio uses that; notes are saved either way, so Paste last note works as ever.

### Show floating pill (`showFloatingPill`), Pill style (`pillDisplayMode`), pill colors

- Connects to: the pill window.
- Off or unavailable: off, the style and colors do nothing.
- UI label: "Not shown while Show floating pill is off" under Pill style.

## History and data

### Keep history (`historyEnabled`), Keep dictations for (`historyRetentionDays`), Keep notes for (`notesRetentionDays`), Save audio clips (`saveAudioClips`)

- Connects to: the local database and the clips folder.
- Engine: both.
- Off or unavailable: with Keep history off, new dictations aren't saved to history; notes and their clips still are.
- Implications: both "Keep" settings are about the text; how long its audio stays is the next entry.
- In the native app: Keep history, the Text column of "Keep for" (rows Dictations and Notes) and Save audio, on Your data.
- UI label: "Keep history is off: new dictations aren't saved, notes still are", under "Keep for" in the native app and under Keep dictations for and Save audio clips in the Tauri app.

### How long audio is kept (`historyAudioRetentionDays`, `notesAudioRetentionDays`)

- Connects to: the clips folder, voice files, failed recordings and the kept "Nothing heard" recording.
- Engine: both.
- Values: 7, 30, 90 or 365 days, `null` for forever, or `"history"`, which no page offers.
  - `"history"` is what settings from before these two existed are read as, and what a missing one means: the audio goes after "Keep dictations for", for notes too, as it did.
  - A new install starts with text forever and audio 30 days.
- Implications:
  - Audio never outlives its text: the shorter of the two windows counts (`AppSettings::retention_windows`), and the stored choice stays as it was made.
  - Failed recordings and the "Nothing heard" recording follow the dictations' audio.
  - A version from before these two drops them when it saves the settings; the audio then follows "Keep dictations for" again.
- In the native app: the Audio column of "Keep for" on Your data, with "Audio is never kept longer than its text."
  It shows the time in force and offers no time longer than its text's.
  While the stored value is `"history"`, the first change of a text time stores both audio times as they were shown, so the audio column never moves by itself.
  History says the time in force beside its title: "1.8 GB audio, kept 30 days".
- In the Tauri app: no control.

### A dictation made a note, and a note made a dictation (History)

- The entry keeps its text, times, audio and summary, and from then on follows the other kind's settings.
- "Keep for": the other row's two times count from when it was recorded, as ever.
  Nothing is deleted by the change itself.
  When a time that is shorter, or already over, would take the text or the audio, History says so and asks before.
- GitHub backup: the entry's line leaves the files of its old kind and is written to those of the new one, if that kind is backed up; History says before when it would leave the backup.
- Assistants: what each may read of dictations and of notes applies by the new kind at once.
- Paste last note finds a dictation made a note; Paste last transcript keeps what it had.

### Keep usage stats (`keepUsageStats`)

- Connects to: the daily totals (`daily_totals`, `app_names`) and the hotkey uses (`hotkey_uses`), all in the database on this PC.
- Engine: both. On by default.
- Off: nothing more is counted, and nothing is held back to count later.
  What was counted stays until "Delete usage stats".
- Implications:
  - The totals don't depend on "Keep history": a dictation that is not kept is counted too, as numbers only.
  - Clearing history, a retention time and "All audio" leave them; the clear's dialog offers to delete them too.
  - The first start with them adds the past days from the history that is still there, once, without the apps and the replacements of those days.
    With the switch off at that start, or after a delete, the past days are not added.
  - They are never in the GitHub backup, an export, the diagnostics or the log, and the assistants' tools have none of the daily totals.
- In the native app: a switch in the History card of Your data, and "Usage stats" with Delete in On this device.
  The **Stats** page and "Your last 6 months" on Home show the numbers; while it is off both say so and have a "Turn on".
- In the Tauri app: no control.

## Local AI

### Use local AI (`notesAnalysisEnabled`), Server address, Model, Analysis prompt

- Connects to: the OpenAI-compatible server, note analysis, the transform selection hotkey.
- Engine: neither (text only).
- Off or unavailable: off, the server, model and prompt are not used and the transform hotkey isn't registered.
- UI label:
  - "Not used while Use local AI is off" under the server, model and prompt.
  - Hotkeys gives the reason on the Transform selection row.

## GitHub backup

### Backup (`githubSyncEnabled`), Repository (`githubRepo`), Back up every transcript (`githubSyncAllTranscripts`)

- Connects to: the GitHub App sign-in and the private repository.
- Off or unavailable: without a connected account, nothing is uploaded and the backup controls say so.

## App

### Launch at startup, Minimize to tray, Open Scribe hotkey hides it (`dashboardHotkeyToggles`), Notifications, Sounds, Developer settings

- Connects to: the operating system and the window.
- Implications: Open Scribe hotkey hides it only matters when the Open Scribe hotkey is bound.
- Launch at startup (`launchAtStartup`) is on for new Windows installs, off for Scribe Dev, and off by default on macOS and Linux (unchanged there).
  On Windows it writes a `Scribe` entry under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` that starts `Scribe.exe --minimized`, so Scribe opens to the tray.
  The same switch is in the tray menu, and Windows lists the entry in Settings > Apps > Startup and Task Manager's Startup tab.
  Scribe writes or switches on the entry only at launch of the installed copy and when the user flips the switch in Scribe; development builds never write it.
  Windows' own switch is mirrored into the setting at launch, when the window is focused and when the tray menu is about to open; switching it off in Windows keeps the entry listed so it can be switched back on there.
  One exception: an entry that points at a missing program (left by releases before v0.8.0 renamed `app.exe` to `Scribe.exe`) is rewritten at launch when the setting is on, even if Windows has it off, because such an entry is not in Windows' list and the user cannot have switched it there.
  At launch the installed copy also records its folder under `HKCU\Software\n8builds.dev\Scribe`, so the release that changes the publisher to n8builds.dev updates in place (see `crates/scribe-core/src/autostart.rs`).

### Automatically check for updates (`autoUpdateCheckEnabled`) and Install updates automatically (`autoInstallUpdates`)

- Connects to: the GitHub release feed.
- Off or unavailable:
  - With checks off, automatic install does nothing.
  - The macOS and Linux builds don't install updates themselves.
- UI label: "Off because Automatically check for updates is off" under Install updates automatically.

### Get beta versions (`betaUpdates`)

- Connects to: the beta channel's feed, `latest-beta.json` on the `beta` pre-release (see `docs/BETA.md`).
- Off by default; settings saved before it existed read as off.
- On: every update check reads the stable feed and the beta feed and takes the newer version, so a release candidate (`0.18.0-rc.1`) installs over this copy, and the final release (`0.18.0`) after it.
- Off again: the copy keeps the version it runs and goes back to the stable feed alone; it updates at the next stable release that is newer, never to an older one.
  The exception: safe mode (after two failed starts) runs before the settings are read, and a copy that still runs a beta version reads the beta feed there whether this is on or off, so a beta that cannot start is repaired by the next beta.
- Off or unavailable:
  - Shown only where Scribe installs its own updates: Windows, installed with the setup (not the MSI). The beta release carries only that setup.
  - With automatic checks off, beta versions are found only by "Check for updates".

### Theme, custom theme, window size (`windowWidth`, `windowHeight`, `windowSizeLogical`)

- Connects to: the main window.
- Implications:
  - A size picked in Appearance is kept in logical pixels and shrinks to fit the screen at launch.
  - Without one, Scribe opens at the largest preset that fits the screen: Large on a 2560x1440 or 1920x1080 screen, Standard at 1920x1080 and 125%, Compact on a 1366x768 laptop.
  - Sizes saved before 0.15 (physical pixels) are ignored, so those users get the preset that suits their screen once.

## Labels still missing

- Open Scribe hotkey hides it has no note when the Open Scribe hotkey is unbound.
- Back up every transcript is not labeled while backup is off; the panel says the account isn't connected instead.
- Parakeet's GPU speedup is not measured, so the GPU row doesn't say how much it helps Parakeet.
