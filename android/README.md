# Scribe for Android

Record on the phone, and the phone turns it into text by itself, without the internet.
This first version has a record widget, the list of notes and transcriptions, and the speed test for speech models, which is now in Settings.
The plan is in [`docs/ROADMAP.md`](../docs/ROADMAP.md), section "Phone".

- App id `dev.n8builds.scribe`, for Android 10 and later (minSdk 29), 64-bit ARM phones only.
- No accounts and no analytics.
- The network is used for one thing: downloading a model the user picks, over HTTPS, from a fixed revision, with its size and SHA-256 checked (`models/ModelStore.kt`).
- Notes and recordings stay in the app's own folder and are left out of Android's backups.
  There is no sync yet, so removing the app deletes them.

## Use it

1. Open Scribe once, press the record button and allow the microphone and notifications.
2. Download the speech model it offers.
   You can record before that; the recordings wait with their sound.
3. Press "Add the widget", or add it from the home screen.
   One tap records without opening Scribe, the next one saves.

The sound is on the disk while it is recorded, so a crash or an empty battery loses about the last second.
A recording that could not be turned into text keeps its sound and can be tried again.
The text is kept for good, and the sound for 30 days, unless Settings says otherwise.

A recording is a transcription, however short or long it is.
It becomes a note when you say so: with "Save as a note" while it records, with "Make it a note" in the notification, or later on its own page.

### Long recordings

There is no longest recording; an hour takes about 115 MB.
It goes on with the screen off and with another app in front.

- **A phone call, or another app that takes the microphone:** Android gives Scribe silence until the microphone is free again.
  Scribe goes on recording and says so on the screen, and afterwards the entry says how much of it is silent.
  What was said before the call is already on the disk.
- **A microphone that stops working:** Scribe opens it again and goes on in the same recording.
  After ten seconds without success it saves what it has.
- **The text** is made after the recording, in pieces of 10 to 20 seconds, and each finished piece is saved.
  When the phone interrupts it, it goes on after the last piece.

## Use the speed test

1. Download a model.
   Keep Scribe open; a stopped download carries on where it was.
2. Tick models and clips, or record a clip of your own.
3. Press Run and leave the app on the screen.
4. Press Copy results.
   The copied text has the numbers, and the text of the two bundled clips.
   Of your own recordings it has only the length.

What the numbers mean:

- **Cold** is loading the model plus the first pass over the clip, in a process that had nothing loaded.
  Android may still have the model file in memory from an earlier run; only the first run after a restart of the phone reads it from storage.
- **Warm** is the same clip again with the model still loaded.
- **Peak memory** is the most the process ever had, and how much of that the phone could not have freed without ending it.
- **Heat** is the highest of Android's thermal levels during the run, and the battery's temperature before and after.
  A phone that is already warm is slower, so let it cool before comparing two models closely.

## How it is built

| Folder | What it does |
| --- | --- |
| `ScribeService.kt` | The one foreground service: it records, downloads models and writes notes down |
| `audio/` | `Microphone` records; `WavWriter` puts the sound on disk while it is spoken; `Player` plays it; `ClipStore` holds the speed test's clips |
| `notes/` | `NoteStore`, the database of notes and transcriptions, and `NoteWriter`, which turns waiting notes into text one after the other |
| `models/` | The list of models with their pinned files, the default one (`DEFAULT_MODEL`), and their downloads |
| `transcribe/` | `Transcriber`, the one small interface for speech to text, its sherpa-onnx version, the cutting of long sound at pauses, and `WriterService`, which runs it in a process of its own (`:writer`) |
| `sync/` | `Hub`, the interface to a sync server, and `Sync`, one round of it; nothing implements `Hub` yet |
| `widget/` | The home screen widget |
| `ui/` | The screens |
| `speedtest/` | The speed test, and `EngineService`, which runs each model on each clip in a new process (`:engine`) |

The model runs in another process than the app, so when Android ends it for using too much memory, the app goes on and says what happened.
In the speed test, a process per run also makes the peak memory exact for that run.
Only one of the two has a model loaded at any time.

### Two rules of Android's

- **Only a tap on the widget or a notification may start the microphone from the background.**
  Going to the foreground again later may make Android look at that right again, so `ScribeService` doesn't do it while it records.
- **Downloading and writing (`dataSync`) get 6 hours a day in the background** on Android 15 and later.
  When they are used up, the work stops and carries on the next time the app is open.

### Made for sync

A note has an id made on the phone (`tx_` and a random UUID), the revision the server last gave it, and a mark when it was changed since.
A removal is kept, so that a late copy from another device doesn't bring the note back.
When the same note was changed in two places, both versions are kept.
Until `ScribeApp.hub` is set, one list shows everything on the phone, with "Note" in front of the notes.
Once it is set, notes and transcriptions have a tab each, and what was dictated on the PC is among the transcriptions.

All models run on [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) (Apache-2.0) with ONNX Runtime (MIT) inside.
Its Android package is published only as a file on its GitHub releases, so `settings.gradle.kts` takes it from there and `gradle/verification-metadata.xml` pins its SHA-256.
To update it, change the version in `gradle/libs.versions.toml` and both checksums in that file.

## Build

JDK 17 and the Android SDK (platform 37) are needed; put the SDK's path in `local.properties` as `sdk.dir=...` or in `ANDROID_HOME`.

```sh
cd android
./gradlew testDebugUnitTest lintDebug assembleDebug
```

The app file is `app/build/outputs/apk/debug/app-debug.apk`.
Pictures of every screen and of the widget, light, dark and with large text, are written to `app/build/screenshots`.

The check with the real models downloads all of them (1.7 GB) with the app's own code and transcribes the bundled clips on a Linux PC.
It is off unless asked for:

```sh
./gradlew :app:testDebugUnitTest --tests '*RealModelsTest' -Pscribe.realModels=/a/folder/for/the/models
```

GitHub builds and tests every change under `android/` (`.github/workflows/android.yml`) and keeps the app file as `scribe-android-debug`.
Each of those files is signed with a throwaway debug key, so Android refuses to install one over another: uninstall Scribe first, which also deletes its notes, models and recordings.
Files built on one PC share that PC's debug key and do install over each other.

## The test clips

| File | What it is | License |
| --- | --- | --- |
| `kennedy-11s.wav` | John F. Kennedy's inaugural address, 1961; the same file as `app/src-tauri/tests/fixtures/jfk.wav` | Public domain (US government work) |
| `gettysburg-60s.wav` | From "Gettysburg National Military Park, Pennsylvania" by Frederick Tilberg (US National Park Service), read by David Wales for [LibriVox](https://archive.org/details/gettysburg_national_military_park_2110_librivox), part 2, 0:36 to 1:36 | Public domain |

## The models

They are downloaded from Hugging Face by the user and are not part of the app.

| Model | Made by | License |
| --- | --- | --- |
| [Parakeet TDT 0.6b v3, int8](https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8) | NVIDIA | CC BY 4.0 |
| [Parakeet Redux, int4](https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-redux-int4) | Moondream, from NVIDIA's model | CC BY 4.0 |
| [Whisper base.en, int8](https://huggingface.co/csukuangfj/sherpa-onnx-whisper-base.en) | OpenAI | MIT |
| [Whisper small.en, int8](https://huggingface.co/csukuangfj/sherpa-onnx-whisper-small.en) | OpenAI | MIT |
| [Kroko streaming, English](https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-en-kroko-2025-08-06) | [Kroko (Banafo)](https://huggingface.co/Banafo/Kroko-ASR) | CC BY-SA for the community models |

All were converted to ONNX by the sherpa-onnx project.
