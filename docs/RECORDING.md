# How a recording is written

This note is about the engine (`crates/scribe-core`), which both shells use.

## The audio goes to disk as it comes

The microphone's buffers reach the recording worker (`audio::recording_worker`), which watches them (level meter, stop rules, mute watch, incremental phrases) and hands them to the writer thread (`recording_file::RecordingWriter`).
The writer trims the silence, converts the audio to 16 kHz 16-bit mono and appends it to `<session>.partial.wav` in the temp recordings folder, as it arrives.
The stop finishes the file and renames it to `<session>.wav`, which everything after the stop reads, as before.

Memory no longer grows with the length of a recording.
Before, the whole recording was kept at the microphone's rate until the stop: about 11 MB a minute at 48 kHz, and the stop added the converted copy on top.
`audio::recording_memory::a_long_recording_keeps_memory_flat` records 30 s, 2 min and 10 min of synthetic 48 kHz audio, each in a test process of its own, and compares the peak heap: about 1 MB, 2 MB and 2.4 MB now (160 MB for 10 minutes before).

## The same WAV as before

The saved file is the same, byte for byte, as the one the stop used to write from memory.
`recording_file::tests::streamed_recording_matches_the_whole_buffer_*` checks it at 48, 44.1, 22.05, 16 and 8 kHz, with the trim on and off, over recordings that reach every case of the trim, cut into buffers of random sizes.

- Leading silence: until the first loud 20 ms window, the file holds the recording from its first sample, since a recording with no loud window is kept whole.
  At the first loud window the file starts over from the 300 ms of padding before it, which is kept in memory until then.
- Trailing silence: audio more than 300 ms after the last loud window is held back from the resampler, because the stop would cut it there, and the resampler's last samples depend on where the recording ends.
  Speech that follows releases it into the file; the stop drops it.
  Up to 5 s of it is held in memory, and a longer pause in `<session>.partial.spool`.
- The sinc resampler gets the same 4096-sample blocks from the same first sample, and is finished the same way.
  The linear fallback (used only when the sinc resampler can't be built) is streamed to the same samples too.

## The disk

The writer's queue holds 256 buffers (about 2.5 s of 10 ms buffers).
When it is full, the recording worker waits up to 5 s for room; the microphone's callback never waits, it only queues buffers for the worker.
After that, or when a write fails (disk full, file locked), the recording ends at once: the worker asks for the stop, and the stop gives the usual recording error, so the app returns to Idle with the error shown.
What was written stays in the temp folder.

## A crash

The header of the file being written is brought up to date after each second of saved audio, so a file left by a crash or a kill is a valid WAV.
At the next start (`data_hygiene::run_startup_maintenance`), each `<session>.partial.wav` that no recording of this run owns has its header set to everything the file holds and moves into the failed recordings folder (`failed/`), where recordings whose transcription failed are kept, pruned to the newest 20, aged out with the History retention and cleared with the History.
Spool files and files with no audio in them are deleted.

## Cancel and too short

A cancel, a silent start ended as a discard, and a recording shorter than the minimum delete the recording's files before the stop returns.
A "no voice" verdict never deletes a recording: it is kept as the "Nothing heard" recording, as before.
