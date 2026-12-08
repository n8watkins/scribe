# Bundled models

## `ggml-silero-v5.1.2.bin`

The Silero VAD v5.1.2 voice detector in ggml form, for whisper.cpp's `whisper-vad-speech-segments` tool (`crates/scribe-core/src/voice.rs`).
Scribe runs it on each finished dictation to tell whether anyone spoke.

- Source: <https://huggingface.co/ggml-org/whisper-vad/blob/main/ggml-silero-v5.1.2.bin>, converted from <https://github.com/snakers4/silero-vad>.
- License: MIT (Silero VAD, Copyright (c) 2020-present Silero Team; the ggml-org/whisper-vad repository is MIT too).
- Size: 885,098 bytes.
- SHA-256: `29940d98d42b91fbd05ce489f3ecf7c72f0a42f027e4875919a28fb4c04ea2cf`.

Replace it only together with a new measurement (`docs/VOICE-CHECK.md`).
