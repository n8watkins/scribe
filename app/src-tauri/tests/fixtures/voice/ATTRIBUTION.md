# Voice check fixtures

A small fixed subset for the voice detector check in CI (`.github/workflows/e2e-windows.yml`, `linux.yml`, `macos.yml`): every `word_*.wav` must count as speech and every `noise_*.wav` must not.
The full measurement uses more data; see `docs/VOICE-CHECK.md` and `tools/voice-check/`.

All files are from the Speech Commands dataset v0.02 test set, by Pete Warden (Google), licensed under Creative Commons Attribution 4.0 International (CC BY 4.0): <https://creativecommons.org/licenses/by/4.0/>.
Source: <http://download.tensorflow.org/data/speech_commands_test_set_v0.02.tar.gz>; paper: Warden, P., "Speech Commands: A Dataset for Limited-Vocabulary Speech Recognition", arXiv:1804.03209 (2018).
The files are unchanged except for their names.

| File | Original |
| --- | --- |
| `word_yes.wav` | `yes/022cd682_nohash_0.wav` |
| `word_no.wav` | `no/03401e93_nohash_0.wav` |
| `word_up.wav` | `up/03401e93_nohash_0.wav` |
| `word_down.wav` | `down/022cd682_nohash_0.wav` |
| `word_left.wav` | `left/022cd682_nohash_0.wav` |
| `word_right.wav` | `right/03401e93_nohash_0.wav` |
| `word_on.wav` | `on/022cd682_nohash_0.wav` |
| `word_off.wav` | `off/03401e93_nohash_0.wav` |
| `word_stop.wav` | `stop/022cd682_nohash_0.wav` |
| `word_go.wav` | `go/022cd682_nohash_0.wav` |
| `noise_1.wav` | `_silence_/1024.wav` |
| `noise_2.wav` | `_silence_/1037.wav` |
| `noise_3.wav` | `_silence_/1041.wav` |
| `noise_4.wav` | `_silence_/1043.wav` |
