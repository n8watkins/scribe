# How a recording is written

This note is about the engine (`crates/scribe-core`), which both shells use.

## The audio goes to disk as it comes

The microphone's buffers reach the recording worker (`audio::recording_worker`), which watches them (level meter, stop rules, mute watch, incremental phrases) and hands them to the writer thread (`recording_file::RecordingWriter`).
The writer trims the silence, converts the audio to 16 kHz 16-bit mono and appends it to `<session>.partial.wav` in the temp recordings folder, as it arrives.
The stop finishes the file and renames it to `<session>.wav`, which everything after the stop reads, as before.

Memory no longer grows with the length of a recording.
Before, the whole recording was kept at the microphone's rate until the stop: about 11 MB a minute at 48 kHz, and the stop added the converted copy on top.
`audio::recording_memory::a_long_recording_keeps_memory_flat` records 30 s, 2 min and 10 min of synthetic 48 kHz audio, each in a test process of its own, and compares the peak heap: about 1 MB for 30 s, and 2.2 MB for 2 minutes, 10 minutes and 20 minutes alike (160 MB for 10 minutes before).

## The same WAV as before

The saved file is the same, byte for byte, as the one the stop used to write from memory.
`recording_file::tests::streamed_recording_matches_the_whole_buffer_*` checks it at 192, 96, 48, 44.1, 22.05, 16 and 8 kHz, with the trim on and off, with pauses held in memory and on disk, over recordings that reach every case of the trim, cut into buffers of random sizes.

- Leading silence: until the first loud 20 ms window, the file holds the recording from its first sample, since a recording with no loud window is kept whole.
  At the first loud window the file starts over from the 300 ms of padding before it, which is kept in memory until then.
- Trailing silence: audio more than 300 ms after the last loud window is held back from the resampler, because the stop would cut it there, and the resampler's last samples depend on where the recording ends.
  Speech that follows releases it into the file; the stop drops it.
  The newest 5 s of it are held in memory, older parts in `<session>.partial.spool`, as the raw samples the resampler needs.
- The sinc resampler gets the same 4096-sample blocks from the same first sample, and is finished the same way.
  The linear fallback (used only when the sinc resampler can't be built) is streamed to the same samples too.

One case differs on purpose: at most 60 s of a pause is held back.
When speech follows a longer pause, the file keeps only the pause's last 60 s (the transcript is the same; the words on both sides are kept).
A recording that ends in such a pause is trimmed exactly as before.
So the spool file never holds more than twice the rest of that minute: 21 MB at 48 kHz, 84 MB at 192 kHz.
The pause could not be stored more compactly: the resampler must be fed the exact samples, and storing them at 16 kHz or 16-bit would change the file.

## The disk

The writer's queue holds 256 buffers (about 2.5 s of 10 ms buffers).
When it is full, the recording worker waits for room while the writer makes progress; the microphone's callback never waits, it only queues buffers for the worker.
The writer releases a long pause that speech ends a slice at a time, between the buffers that keep coming, so the queue keeps moving.
When the writer makes no progress at all for 5 s, or a write fails (disk full, file locked), the recording ends at once: the worker asks for the stop, and the stop gives the usual recording error, so the app returns to Idle with the error shown.
What was written is kept in the failed recordings folder (`failed/`).

A spool file that can't be written or read does not fail the recording: the pause it held is left out, and the speech on both sides of it is kept.

The stop waits for the writer at most 10 s in all (queueing the stop, the rest of the queue, the pause speech released, the resampler's end and the rename), and less when the writer makes no progress for 5 s.
That wait happens with the audio service's lock held, so it is the longest anything waiting for that lock can wait on the writer.
If the stop gives up, it reports the recording error, and the writer, when it gets there, moves the file into `failed/` instead of finishing it.
The rename at the stop is tried four times over 300 ms, in case another program has the file open for a moment; if it still fails, the recording is moved into `failed/` and the stop reports the error.

## Who owns the files

While the writer has its files open, no other process can take them: on Windows no one else may open them to write, and elsewhere the writer holds an exclusive lock on each.
The installed native app and the Tauri app can share the temp folder, so the startup rule below skips any file it can't open the same way.

## A crash

The header of the file being written is brought up to date after each second of saved audio, and when a pause starts being held back, so a file left by a crash or a kill is a valid WAV that ends at most a second before the crash, or, during a pause, with the phrase before it (all but the resampler's last block, under 0.1 s at 48 kHz).
At the next start (`data_hygiene::run_startup_maintenance`), each `<session>.partial.wav` that no running Scribe owns has its header set to everything the file holds and moves into the failed recordings folder (`failed/`), where recordings whose transcription failed are kept, pruned to the newest 20, aged out with the History retention and cleared with the History.
Spool files and files with no audio in them are deleted.
The log line names the folder only by kind when the shell asks for that (`LogPaths::ByKind`, the native shell), and no new log line names a file.

## Quitting

A clean exit while recording (`Core::shutdown`) discards the recording exactly as a cancel does, its files deleted before the shutdown returns.
Only a crash or a kill leaves a partial file, for the next start.

## Cancel and too short

A cancel, a silent start ended as a discard, and a recording shorter than the minimum delete the recording's files before the stop returns.
A writer that is busy at that moment can't bring them back: it deletes whatever it still had when it stops.
A "no voice" verdict never deletes a recording: it is kept as the "Nothing heard" recording, as before.

## When the stop fails

A stop that fails (the file could not be finished) drops the recording's incremental session too, since no transcription will collect it.
