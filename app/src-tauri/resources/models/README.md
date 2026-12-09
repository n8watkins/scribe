# Bundled models

## `ggml-silero-v5.1.2.bin`

The Silero VAD v5.1.2 voice detector in ggml form, for whisper.cpp's `whisper-vad-speech-segments` tool (`crates/scribe-core/src/voice.rs`).
Scribe runs it on each finished dictation to tell whether anyone spoke.

- Source: <https://huggingface.co/ggml-org/whisper-vad/blob/main/ggml-silero-v5.1.2.bin>, converted from <https://github.com/snakers4/silero-vad>.
- License: MIT (Silero VAD, Copyright (c) 2020-present Silero Team; the ggml conversion, Copyright (c) 2023-2026 The ggml authors, is MIT too).
- Size: 885,098 bytes.
- SHA-256: `29940d98d42b91fbd05ce489f3ecf7c72f0a42f027e4875919a28fb4c04ea2cf`.

Replace it only together with a new measurement (`docs/VOICE-CHECK.md`).

### License notices

The file is Silero VAD's model, converted to ggml form with whisper.cpp's converter and published by ggml-org/whisper-vad.
That repository declares the MIT license (`license: mit` in its model card) but publishes no copyright line of its own (it has no LICENSE file; checked 2026-12-08).
The conversion comes from the ggml project's whisper.cpp, so its notice is given here beside Silero's.

#### Silero VAD

MIT License

Copyright (c) 2020-present Silero Team

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

#### The ggml conversion (ggml-org/whisper-vad, whisper.cpp)

MIT License

Copyright (c) 2023-2026 The ggml authors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
