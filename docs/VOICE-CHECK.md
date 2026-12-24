# Is there speech in a recording?

Speech models write text for audio with no speech in it: "Thank you.", "you", "Thanks for watching!", music notes.
A dictation where nothing was said must not type that, but Scribe must never throw away words someone said.
The code is `crates/scribe-core/src/voice.rs` (the decision), `crates/scribe-core/src/dictation.rs` (where it runs) and `crates/scribe-core/src/nothing_heard.rs` (the kept recording).

## The rule

Scribe never deletes a recording because it judged it empty.
A recording that ends "Nothing heard" is kept (the last one, replaced by the next) and "Transcribe anyway" on the notice or in History transcribes it.
Only a recording of exact digital silence (a muted microphone) is not kept: nothing could have been said.
If it cannot be kept (a disk error), it is quarantined in `failed/` like a failed transcription, and the notice offers no "Transcribe anyway".
If it can be neither kept nor quarantined, it stays in the temp folder where it was recorded; only the 24-hour stale-temp sweep may remove it.

## Where the kept recording lives

It follows the privacy settings (`nothing_heard.rs`):

| Settings | Where | When it goes |
| --- | --- | --- |
| History and "Save audio clips" both on | `<app data>/nothing-heard/` | replaced by the next one, after "Transcribe anyway", on "Clear history", once older than the History retention window (checked at startup, after every saved dictation and when the window is changed), or when either setting is turned off (it then lasts this run only) |
| History or "Save audio clips" off | `<app cache>/nothing-heard/` (the app's temp area), this run only | when the next dictation ends, when Scribe exits, at startup at once (so never after a restart or a crash), and on "Clear history" |

"Clear notes" forgets it when it was a note.
The startup sweep runs in each shell's setup, before any command or dictation can read or keep a recording, never on the later clean-up thread.
It also removes half-kept leftovers (audio without a readable description, or the reverse, from a crash mid-write); the description is written to a partial file and renamed into place.
A recording dated after now (the clock was set back) counts as recorded now, so the retention window still runs out for it.
Every change to the kept recording runs under one lock, a leaf: while it is held nothing takes the database or any other lock, and no caller holds the database lock when it calls in (the rule is written at `nothing_heard::LOCK`).
So the settings are read outside that lock: a keep reads them, keeps the recording, then reads them again and moves a saved recording to this run only if History or "Save audio clips" was turned off meanwhile.
A settings change stores the new settings first, then moves a saved recording, so whichever order the two run in, the recording never stays saved.
"Clear history", "Clear notes" and saving a combined transcript are one shared function each in `data_hygiene.rs`, used by both shells, and each lets go of the database before it touches the kept recording.

The "Nothing heard" notice with "Transcribe anyway" stays until it is used or dismissed, later plain notices never push it out, and it shows even when in-app notifications are off or right after a lost microphone: it is the only way, besides History, to get those words back.
The History row for it reloads after every dictation, and a note's recording shows in Notes rather than History.

"Transcribe anyway" never pastes (the user is in Scribe's window, or long past where they meant to type).
Its text is kept the way a dictation's text is: in History when History is on; with History off, only in the Last Transcript Buffer (Paste last, Copy last), as with any dictation, and the notice says so; a note goes to Notes either way.
It saves the audio as a clip ("Save audio clips") only when the recording was kept with the app's data; a recording kept for this run only never becomes a clip, so it can't outlive the run through the transcript that points at it.
It transcribes a copy, made under the lock so a recording being replaced at that moment is never copied halfway.
If it fails (no speech model, say), or hears nothing again, its temporary copy is deleted and nothing goes to `failed/`; the kept recording stays where it was for another try.

## The decision

Two signals, over the whole recording once it ended, on the 16 kHz WAV the speech model would read:

- the voice detector: Silero VAD v5.1.2 (MIT), run by whisper.cpp's own `whisper-vad-speech-segments` tool, shipped next to whisper-server, with a 60 ms minimum speech length (whisper.cpp's default of 250 ms drops about one single word in ten);
- the loudness gate Scribe always had: some 30 ms at speech level (`audio::wav_has_speech`).

| Detector | Gate | What happens |
| --- | --- | --- |
| speech | passes | transcribed and typed, as always |
| no speech | fails | not transcribed; "Nothing heard", recording kept |
| speech | fails (quiet speech) | transcribed; typed unless the text is only a classic silence phrase ("you", "Thank you.", "Thanks for watching!", music notes) |
| no speech | passes (a click, noise) | transcribed; typed unless the text is only a silence phrase or a noise word ("Oh.", "Uh.", "Okay.", "So", "Thanks.") |
| can't run | passes | transcribed; typed unless the text is only a classic silence phrase (short words like "Okay." and "So" are typed, as before the detector) |
| can't run | fails | not transcribed; "Nothing heard", recording kept (as the old gate did, but kept) |

Text that is held back is not typed or saved, and the recording is kept for "Transcribe anyway".
Nothing the old gate let through is skipped untranscribed, so the detector can only stop a paste, never a transcription.
Without the detector (not bundled, failed, or slower than 10 s), the gate decides as before and only the classic silence phrases are held back: without the detector nothing says a short word was noise.
The detector's output is read while it runs, so a long dictation (thousands of segment lines) never fills a pipe and stalls it into the time limit.

## While the person is talking

With live transcription (the default), the text is put together from phrases transcribed while the person talks (`incremental.rs`), and loudness decides what a phrase is.
Loudness can't tell a breath from a soft "Thank you.", so the detector is asked there too, about parts of the dictation:

| Part | Detector | What happens |
| --- | --- | --- |
| A phrase with under 500 ms of sound, or none at the speech level | voice | transcribed and added, "Thank you." included |
| | no voice | left out, without running the speech model: a stop key, a mouse click, a breath |
| | can't tell | transcribed and added; only when it never reached the speech level are the classic silence phrases left out |
| Any other phrase | not asked, unless its text is only a silence phrase or a noise word; then "no voice" leaves it out | |
| Audio in no phrase (all of it under the silence level) with a faint sound in it (`audio::FaintSound`) | voice | transcribed on its own and added; when nothing was said before it, a word may be cut at its end, or the model writes nothing or only a classic silence phrase for it, as for "can't tell" |
| | can't tell | the live text is given up and the whole recording is transcribed at the stop |
| | no voice | nothing |
| The end of a phrase, more than 10 dB softer than the rest and after a pause of 400 ms or more (`SoftEnding`) | voice | the model gets the phrase with that ending as loud as the rest (at most 24 dB louder) |
| | no voice, or can't tell | the model gets the phrase as it is |

A phrase under 500 ms of sound that only repeats the words before it is left out as the model's echo of its prompt only when the detector can't tell: with a voice, the person said it twice.

What is left out here is left out of the text only: the recording is whole, and goes where every dictation's recording goes.
The detector looks for a voice at a threshold of 0.35 here (0.5, the tool's default, for a whole recording), since a miss would leave words out without a notice.
On short words cut as a live phrase is (30 words, 3 Piper voices, at three levels down to -38 dBFS) it heard 270 of 270, and none of 60 key clicks, 60 breaths and 60 bursts of typing, at 0.5, 0.35 and 0.25 alike; on the committed real clips (`app/src-tauri/tests/fixtures/voice/`) it is right on all 14 at each.
It gets at most 3 s, and one failure ends the asking for that dictation.

Ordinary speech never waits for it.
A last phrase that is short or soft waits for one run of the tool before it is transcribed, and a click at the stop is done sooner than before, because the speech model no longer runs for it.
Falling back to the whole recording costs one transcription of all of it after the stop: on a long dictation and a slow PC that is long.
It is also not sure to have the quiet words: beside louder speech the model leaves them out ("Last words" below), so it is only used when they can't be transcribed on their own.
`incremental::tests::a_click_after_a_pause_adds_no_words`, `a_soft_thank_you_after_a_pause_is_kept`, `without_the_detector_no_words_are_lost`, `ordinary_speech_is_not_checked`, `a_very_quiet_word_after_a_pause_is_transcribed_on_its_own`, `speech_too_quiet_for_a_segment_goes_to_the_whole_recording`, `a_soft_word_at_the_end_of_a_phrase_is_raised`, `a_repeat_said_after_a_pause_is_not_an_echo` and `silence_between_phrases_is_not_checked` check this.

### Last words

A sentence, a pause and one more word, through the trim, the live phrases, the detector and whisper-server (v1.9.1, small.en-q5_1, CPU, default settings).
The sentences and most words are made speech (Kokoro, 3 voices), in a quiet made room; the real words are from Speech Commands.
Lost means that nothing was typed for the word; a word the model took for another one is not counted as lost.

| The last word | Lost before | Lost now | Misheard before | Misheard now |
| --- | --- | --- | --- | --- |
| Said in one go with the sentence: 0, -12, -18 or -24 dB, fading, cut at its end, with room noise | 0 of 120 | 0 of 120 | 2 | 2 |
| 1 s later, 12 dB softer | 2 of 15 | 1 of 15 | 0 | 1 |
| 1 s later, 18 dB softer | 8 of 15 | 0 of 15 | 0 | 2 |
| 1 s later, 24 dB softer | 13 of 15 | 0 of 15 | 0 | 2 |
| 3.5 s later, 18 dB softer | 5 of 15 | 1 of 15 | 1 | 0 |
| 3.5 s later, 24 dB softer | 14 of 15 | 2 of 15 | 0 | 2 |
| 3.5 s later, 24 dB softer, a real word | 20 of 20 | 12 of 20 | 0 | 4 |
| 3.5 s later, repeating the words before it | 22 of 36 | 0 of 36 | 0 | 0 |

With a click, a breath, typing, room noise or silence in place of the word, 2 of 72 got invented words before and the same 2 now, both in room noise at the speech level.
Very quiet breaths, typing and room noise, after 1 s and after 3.5 s, got none in 160 now; they were not measured before the change.

"Before" is main at 5d6b24a.
One short word on its own is often misheard at any level: 9 of the 20 real words at the level of the sentence before, 10 now.

## Cost

Measured on Linux (WSL, 14 threads) with whisper.cpp v1.9.1, CPU only, 2 threads:

- a 1 to 11 s dictation: about 10 ms, 11 MB peak memory, in a process that exits at once;
- 100 s of speech: 150 ms, 16 MB peak;
- the tool is about 0.6 MB (statically linked on Linux and macOS; on Windows it uses the whisper and ggml DLLs Scribe already ships), the model 0.9 MB.

On Windows CI runners (the `Speech check: ... (in …)` log line), the native proofs job measured 124 ms for a 22.7 s dictation and 316 ms for a 0.6 s one, but 6.6 to 8.2 s for 11 to 13 s dictations while the runner was loading the Parakeet model at the same time, and the end-to-end job 2.6 s for one dictation.
So the check must not sit in front of the model: when the loudness gate passes (every dictation with speech in it), the detector runs on its own thread beside the speech model and only decides, at the end, whether the text is typed; it adds no wait unless it is slower than the model.
Only when the gate fails (nothing at speech level) does Scribe wait for the detector before deciding whether to run the model at all, and the detector gets at most 10 s (`DETECTOR_TIMEOUT`) before it counts as not run.
How long the detector takes on the owner's PC while a game runs is not measured.

## Measured

Data (not in the repository; `tools/voice-check/README.md` says how to fetch and run it):

- LibriSpeech dev-clean-2 (CC BY 4.0), 52 utterances from 26 speakers, as recorded and in variants;
- Speech Commands v0.02 test set (CC BY 4.0), 40 recordings each of yes, no, up, down, left, right, on, off, stop and go (400), as recorded and in variants, and its background noise (dishes, a running tap, an exercise bike, a cat, white and pink noise);
- synthetic key clicks in a quiet room (the dictation key at the start and at the stop), typing and breath.

Miss: the speech was not typed (it stays recoverable with "Transcribe anyway").
False accept: something was typed for a clip with no speech.
"Old gate" is what Scribe did before this change (gate passes: transcribed and typed).

| Condition | n | Silero alone (miss) | Old gate (miss) | Scribe now, base.en | Scribe now, small.en |
| --- | --- | --- | --- | --- | --- |
| Continuous speech, 16 kHz | 52 | 0% | 0% | 0% | 0% |
| Continuous speech, 48 kHz | 52 | 0% | 0% | 0% | 0% |
| Continuous speech, 44.1 kHz | 52 | 0% | 0% | 0% | 0% |
| Peak -6 dBFS | 52 | 0% | 0% | 0% | 0% |
| Peak -18 dBFS | 52 | 0% | 3.8% | 0% | 0% |
| Peak -24 dBFS | 52 | 0% | 88.5% | 0% | 0% |
| Far microphone (reverb, -12 dB, room tone) | 52 | 0% | 7.7% | 0% | 0% |
| Over real noise, 5 dB | 52 | 0% | 0% | 0% | 0% |
| Over real noise, 0 dB | 52 | 9.6% | 0% | 1.9% | 1.9% |
| Over music-like sound | 52 | 0% | 0% | 0% | 0% |
| Single word as recorded | 400 | 0.7% | 0.5% | 0% | 0% |
| Single word in a 48 kHz dictation (room before and after) | 400 | 2.0% | 0.5% | 0.7% | 0.7% |
| Single word, peak -6 dBFS | 400 | 0.7% | 0% | 0% | 0% |
| Single word, peak -18 dBFS | 400 | 0.7% | 3.5% | 0.5% | 0.5% |
| Single word, peak -24 dBFS | 400 | 1.0% | 94.0% | 1.2% | 1.0% |

| Condition (no speech) | n | Silero alone (false accept) | Old gate (false accept) | Scribe now, base.en | Scribe now, small.en |
| --- | --- | --- | --- | --- | --- |
| Background noise, 1 s | 200 | 0% | 53% | 0.5% | 0% |
| Background noise, 3 s | 6 | 0% | 67% | 0% | 0% |
| Background noise, loud | 6 | 17% | 100% | 17% | 17% |
| Key clicks in a quiet room | 30 | 0% | 100% | 0% | 0% |
| Typing | 10 | 0% | 100% | 0% | 0% |
| Breath | 10 | 0% | 0% | 0% | 0% |

Against the targets:

- At most 1% missed at normal level, single words included: met (0% to 0.7%).
- No worse than the old gate where it passed: not fully met. On 3 of 400 single words in a dictation and 1 of 52 utterances over 0 dB noise, the old gate passed and the model wrote only "you", "Oh" or "Um" for a word it misheard ("no", "off", "up"); Scribe now holds that text back (the recording is kept), where it used to type the wrong word.
- No key click or room noise typed: met on clicks, typing, breath and quiet room noise. The one loud-noise false accept is a cat meowing, which the detector takes for a voice; the model wrote "Ugh." and it is typed.

Not measured: real whispers (no licensed whispered speech found; a whisper has no pitch, and the detector's behavior on it is unknown), children's voices, and real keyboard recordings (ESC-50 has them but is CC BY-NC, so it can be used locally only and nothing from it is committed).

The silence and noise phrases are what whisper base.en and small.en wrote for the non-speech clips above (English only); the lists in `voice.rs` and `tools/voice-check/phrases.py` must stay the same.

## In CI

The Windows end-to-end, Linux and macOS jobs run the shipped tool on `app/src-tauri/tests/fixtures/jfk.wav`.
The Windows end-to-end job also runs it on a fixed subset (`app/src-tauri/tests/fixtures/voice/`, 10 single words and 4 background noise clips from Speech Commands, CC BY 4.0, see `ATTRIBUTION.md` there): every word must be speech and every noise clip not.
Packaged builds must find it:

- the Windows end-to-end job's "nothing said" scenario checks the app logged `Speech check: detector Some(false)` (the detector ran) and kept the recording;
- the native proofs job checks the native shell's dictation logged `Speech check: detector Some(true)`;
- the release job checks the installed copy contains the tool and the model;
- the updater job runs the tool it stages;
- `voice::tests::the_bundled_model_is_the_measured_one` pins the model's size, SHA-256 and license note.
