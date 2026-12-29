# Scribe for Android

The start of Scribe on the phone.
Today it is one screen, "Speed test", which answers the question the rest depends on: which speech model is fast enough on a real phone, with the sound never leaving it.
The plan is in [`docs/ROADMAP.md`](../docs/ROADMAP.md), section "Phone", and [`docs/NOTE-SYNC.md`](../docs/NOTE-SYNC.md).
The screen is plain on purpose; its look comes later.

- App id `dev.n8builds.scribe`, for Android 10 and later (minSdk 29), 64-bit ARM phones only.
- No accounts and no analytics.
- The network is used for one thing: downloading a model the user picks, over HTTPS, from a fixed revision, with its size and SHA-256 checked (`models/ModelStore.kt`).
- Recordings stay in the app's own folder and are left out of Android's backups.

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
| `audio/` | `RecorderService` records in a microphone foreground service; `WavWriter` puts the sound on disk while it is spoken; `ClipStore` holds the clips |
| `models/` | The list of models with their pinned files, and their downloads |
| `transcribe/` | `Transcriber`, the one small interface for speech to text, its sherpa-onnx version, and the cutting of long sound at pauses |
| `speedtest/` | The screen, and `EngineService`, which runs each model on each clip in a new process (`:engine`) |

A process per run makes the peak memory exact for that run, and when Android ends it for using too much, the app is still there to say so.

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
Pictures of the screen are written to `app/build/screenshots`.

The check with the real models downloads all of them (1.7 GB) with the app's own code and transcribes the bundled clips on a Linux PC.
It is off unless asked for:

```sh
./gradlew :app:testDebugUnitTest --tests '*RealModelsTest' -Pscribe.realModels=/a/folder/for/the/models
```

GitHub builds and tests every change under `android/` (`.github/workflows/android.yml`) and keeps the app file as `scribe-android-debug`.
Each of those files is signed with a throwaway debug key, so Android refuses to install one over another: uninstall Scribe first, which also deletes its models and recordings.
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
