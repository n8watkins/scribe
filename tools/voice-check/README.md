# Voice check measurement

Measures Scribe's speech decision (`crates/scribe-core/src/voice.rs`) on real speech and real noise; the results are in `docs/VOICE-CHECK.md`.
Not run in normal CI: the data is several gigabytes.
A small fixed subset runs in the Windows end-to-end job instead (`app/src-tauri/tests/fixtures/voice/`).

Needs `sox`, `soxi`, Python 3, `cmake` and a C++ compiler.
Everything goes in one work folder, `VOICE_CHECK_DIR`, outside the repository.

1. Fetch the data into `$VOICE_CHECK_DIR/data` (all CC BY 4.0; keep the attribution if any of it is ever published):
   - `libri/`: <https://www.openslr.org/resources/31/dev-clean-2.tar.gz> (LibriSpeech, mini), unpacked so `libri/LibriSpeech/dev-clean-2` exists;
   - `sc_test/`: <http://download.tensorflow.org/data/speech_commands_test_set_v0.02.tar.gz>, unpacked;
   - `sc_full/_background_noise_/`: from <http://download.tensorflow.org/data/speech_commands_v0.02.tar.gz> (only that folder is used).
2. Build the whisper.cpp version CI pins (`WHISPER_CPP_VERSION` in `.github/workflows/e2e-windows.yml`) into `$VOICE_CHECK_DIR/whisper.cpp/build` with the targets `whisper-cli` and `whisper-vad-speech-segments`.
3. Put `ggml-silero-v5.1.2.bin` (from `app/src-tauri/resources/models/`) and the speech models to compare (`ggml-base.en.bin`, `ggml-small.en.bin`) in `$VOICE_CHECK_DIR`.
4. Run, from this folder:

```sh
export VOICE_CHECK_DIR=/path/to/work
python3 -I prep.py                                  # the clips and out/lists.tsv
python3 -I measure.py                               # out/vad.tsv: detector and old gate per clip
python3 -I transcribe.py vad.tsv base.en all        # out/text_base.en.tsv
python3 -I phrases.py vad.tsv base.en               # what the model wrote for noise, and the table
```

`measure.py` takes the model path and extra tool options as arguments, to compare settings (`--vad-threshold`, `--vad-min-speech-duration-ms`; the tool's short forms are not all parsed).
