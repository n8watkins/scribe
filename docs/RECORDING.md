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

- What counts as loud: a 20 ms window at twice the level of the quietest one of the last 5 to 10 s, which is the room, since speech has gaps (`audio::FaintSound`).
  From 0.015 (RMS, full scale 1) up a window is always loud, and below 0.003 never.
  So a very quiet first or last phrase stays in the file, while a room's own steady noise is still trimmed.
  `recording_file::tests::a_very_quiet_phrase_at_either_end_is_not_trimmed` checks this.
- Leading silence: until the first loud 20 ms window, the file holds the recording from its first sample, since a recording with no loud window is kept whole.
  At the first loud window the file starts over from the 300 ms of padding before it, which is kept in memory until then.
- Trailing silence: audio more than 300 ms after the last loud window is held back from the resampler, because the stop would cut it there, and the resampler's last samples depend on where the recording ends.
  Speech that follows releases it into the file; the stop drops it.
  The newest 5 s of it are held in memory, older parts in `<session>.partial.spool`, as the raw samples the resampler needs.
- The sinc resampler gets the same 4096-sample blocks from the same first sample, and is finished the same way.
  The linear fallback (used only when the sinc resampler can't be built) is streamed to the same samples too.

Nothing is ever cut from the middle of a recording.
A quiet stretch can be soft speech, and before this change Whisper got all of it, so however long a pause is, all of it is held until speech releases it or the stop drops it.
`recording_file::tests::a_quiet_stretch_of_minutes_is_kept_whole` checks a 3-minute quiet stretch followed by speech, through the spool file, byte for byte against the old stop.

The spool file holds 32-bit samples at the microphone's rate.
No smaller form is exact: the resampler must be fed the exact samples, and microphones deliver arbitrary floats (Windows delivers floats, and the channels that carry sound are averaged), so storing them at 16 kHz or 16-bit would change the file.
So the spool file can grow to the whole recording less the 5 s in memory.
At the longest recording ceiling (60 minutes) that is 691 MB at 48 kHz, 1.4 GB at 96 kHz and 2.8 GB at 192 kHz.
When speech releases a pause, the spool file is read back from its start, moved down as it is read, and emptied once read; it is deleted at the stop and at a cancel.
Releasing it costs little: the resampler converts a minute of audio in about 20 ms in a release build, so even an hour-long pause is about 1.2 s of work.

The one exception: a spool file that can't be written or read (a full disk) does not fail the recording, and only the pause it failed in is left out.
The newest 5 s of that pause in memory are kept, the speech on both sides of it is kept, the log says so with the session id only, and the next pause tries the spool file again.
`recording_file::tests::a_spool_that_breaks_once_loses_only_that_pause` checks this.

## The disk

The writer's queue holds 256 buffers (about 2.5 s of 10 ms buffers) in normal use.
When it is full, the recording worker waits for room, but only while the writer keeps moving and for at most 250 ms after the buffer was captured; the microphone's callback never waits, it only queues buffers for the worker.
The writer releases a long pause that speech ends a slice at a time, between the buffers that keep coming, so the queue keeps moving.

A disk that stops answering for a while (an antivirus scan, a disk waking up) does not fail the recording.
Past those 250 ms the worker queues each buffer anyway, and the audio waits in memory until the disk is back; the worker, with the level meter, the stop rules and the mute watch, never runs more than 250 ms behind the microphone.
When the disk answers again the writer works through what waited, in order: nothing is lost, and the WAV is the same, byte for byte, as with a disk that never stopped.
`recording_file::tests::a_disk_frozen_for_30_s_loses_nothing` checks this, and `audio::recording_memory::a_frozen_disk_holds_the_audio_in_memory_then_lets_it_go` checks that 30 s at 48 kHz wait in memory (about 6.7 MB) and that memory is back to the usual 2.2 MB once the writer has caught up.

What may wait is bounded at 2 minutes of audio: 23 MB at 48 kHz, 46 MB at 96 kHz, 92 MB at 192 kHz.
The flat memory of a recording is about normal use, where the queue stays nearly empty; the bound only covers a disk that stopped, and freezes of seconds, rarely half a minute, are what it is for.
A disk that keeps moving but is slower than the microphone is told apart from one that stopped.
The worker counts the backlog that builds up while the writer keeps moving (it took something within the last 250 ms); what builds up while the writer is still is not counted, and catching up counts it down.
Past 20 s of audio counted that way (`recording_file::LAG_LIMIT`, 15 MB at 192 kHz), the disk will not catch up, and the recording ends then rather than at the stop.
`recording_file::tests::a_disk_slower_than_the_microphone_fails_the_recording_early` checks this with a writer that takes a buffer every 10 ms, and that the file kept holds every buffer queued.

A recording ends at once, as a failed write does, when:

- a write fails (disk full, file locked);
- the disk falls more than 20 s behind the microphone while it keeps moving ("The disk fell 20 s behind the microphone.");
- more than 2 minutes of audio wait for the disk (a disk that is not coming back).

In each case the worker asks for the stop, and the stop gives the usual recording error, so the app returns to Idle with the error shown.
What was written is kept in the failed recordings folder (`failed/`); when the stop gave up on a disk that was not answering, the writer, once it does, still writes everything that waited for it before keeping the file there.

A disk that never comes back leaves that writer thread waiting on it, with up to the 2 minutes of audio that waited in memory, for each recording that met it, until the disk answers or Scribe exits.
That is the known bound: up to 120 s of audio per stuck writer thread, about 23 MB at 48 kHz and 92 MB at 192 kHz.
The audio is not dropped: a disk that answers late still gets all of it, and a Scribe that exits first leaves the `.partial.wav` for the next start.

## How long the stop can take

The stop takes the recording out of the audio service under its lock, then lets the lock go before it waits: the device list, the test clip's audio, the data-hygiene sweep and the shutdown never wait for a slow finish.
A start pressed meanwhile records beside it; see "The next dictation" below.
`audio::live_check_end_to_end::a_stop_waiting_for_the_disk_holds_nothing_else_up` checks this while the disk holds the stop.
After the grace that keeps the last word (everything heard until 400 ms after the stop, with at most 500 ms more for audio that arrives late, and cut short within 50 ms when Windows reports the microphone gone), the stop starts a clock shared with the recording worker's writer (`recording_file::StopClock`).
From then on, the buffers the worker still has to queue (each waits at most 250 ms, as above) and the finish of the file (the rest of the writer's queue, the pause speech released, the resampler's end and the rename) share one limit of 10 s; each wait looks every 50 ms, so it can run over by that much.
Past the 10 s the stop keeps waiting only while the writer keeps moving (it made progress within the last second), up to a hard cap of 60 s: a long pause that speech released just before the stop, read back from a slow disk, is saved instead of failed.
The cap covers the longest such finish, a pause of nearly the whole 60-minute recording at 192 kHz (2.8 GB read back at about 100 MB/s, about 28 s), plus the 20 s the slow-disk rule lets queue up; a writer that stops moving fails the stop a second after the 10 s.
Past the 10 s, and only then, the stop also estimates what is left (the queue and the pause still to release) from the writer's pace over the last second, a sliding window, at each look; when every estimate for a whole second says it would not be done by the cap, it fails at once, with the file kept, instead of holding the app up to the cap for nothing ("Saving the rest would take about N s more, past the 60 s limit.").
A slow start (an antivirus scanning the spool file as it opens, a disk waking) is not held against a writer that then speeds up.
`recording_file::tests::a_finish_that_keeps_moving_outlasts_the_limit` checks that such a finish is saved, byte for byte the same, `a_slow_first_second_then_a_fast_disk_saves` that a slow first second is not judged, `a_finish_that_cannot_make_the_cap_ends_at_once` that one that would not make the cap is not waited for and keeps every byte, and `a_finish_past_the_limit_ends_once_the_writer_stops_moving` that a still writer is not waited for.
The stop gives up sooner when the writer makes no progress for 5 s.
When it gives up, it reports the recording error, and the writer, when it gets there, writes what was queued and moves the file into `failed/` instead of finishing it under its name: the recording is never lost and never reported saved.
`audio::live_check_end_to_end::a_stop_with_a_crawling_disk_ends_within_its_limit` checks this from the press of the stop, with a disk four times slower than the microphone: the error comes before the writer is done (no clock is read), and the file kept holds all of it.

Two things outside the writer also run inside that time and are not cut short by it.
The incremental transcription makes its last phrase (at most 25 s at 16 kHz, 800 KB) into a WAV in memory.

Live phrases wait in memory, 2 at most (`incremental::SEGMENTS_IN_MEMORY`); when transcription is slower than speech, later ones go to their own files, written by a spill thread, never by the recording worker, so a disk that stops answering does not hold up the level meter, the stop rules or the ceiling.
When that thread is 2 phrases behind as well (`SPILL_QUEUE`), the live transcript is given up and the whole recording is transcribed from its WAV at the stop, as when a phrase fails: nothing is lost, and at most 5 phrases (about 4 MB) are ever in memory.
A phrase file whose phrase was dropped before it was written (the session ended) is deleted once written.
`incremental::tests::segments_past_the_memory_bound_go_to_files` and `a_frozen_disk_never_holds_the_recording_worker_up` check this.

A phrase starts 300 ms before its first sound: a word often starts below the level that counts as sound, and without that start Whisper writes another word ("Voice the load" for "Hoist the load").
A phrase ends at a pause, or at the length cap (25 s) when the speaker does not pause.
At the cap it is sent also when all of it was soft (never at the speech level): it can be soft speech, and nothing goes back to the whole recording for it.
`incremental::tests::a_segment_starts_with_the_audio_just_before_its_first_loud_chunk`, `soft_sound_at_the_hard_cap_is_sent_never_discarded` and `a_soft_remark_before_a_long_think_is_sent` check this.
At the cap it is cut in the longest silence of its last 3 s (at least 40 ms, so the gap between two words rather than the short closure before a "p" or "t"), or in a noisy room at its quietest 20 ms, never at the cap itself, which can fall inside a word and hand each phrase half of it; the audio after the cut starts the next phrase, unless it is only silence.
`incremental::tests::the_cap_cuts_in_the_gap_between_words_not_inside_one` and `the_cap_cut_prefers_a_word_gap_to_a_closure` check this.
The phrases' texts are joined with a space, with these repairs, each checked by a test in `incremental::tests`:
- a phrase's leading punctuation is dropped, except a "." that starts a number or name (".5", ".NET"); a leading "," or ";" followed by a lowercase word turns the period that closed the phrase before into that mark ("Monday, and then"), or after an abbreviation adds it ("etc., and so on"); a capital after it starts a new sentence and the period stays;
- a contraction a phrase starts with ("'re", "n't") is attached to the word before, but not a quoted letter ("'S' is for snake");
- a near-silent phrase (under 500 ms of sound above the silence level, so a quiet speaker's words count) transcribed by Whisper, which is prompted with the text so far, is dropped when it only repeats the 2 or more words the text ends with and the voice detector can't tell whether there is a voice in it: Whisper echoes its prompt on near-silence. A phrase with real speech, one the detector hears a voice in ("No, no." said again after a pause), a one-word reply ("OK."), and anything from Parakeet, which has no prompt, are never taken for an echo.

A phrase that is only a click or a breath is left out, and speech too quiet to start a phrase sends the whole recording to the speech model at the stop: see [VOICE-CHECK.md](VOICE-CHECK.md), "While the person is talking".
Inside one phrase, whisper-server is asked to wrap its lines only between words (`split_on_word`): it wraps every 60 characters, and a wrap inside a word left "orche stration" in the text.

A cancel, and a recording shorter than the minimum, wait up to 1 s more for the writer to stop after deleting the files.

The rename at the stop is tried four times over 300 ms, in case another program has the file open for a moment; if it still fails, the recording is moved into `failed/` and the stop reports the error.

## The next dictation

A press to start while the last dictation is still being finished (its last word's grace, the transcription, the paste, the save) opens the microphone at once (`next_dictation`).
The recording runs beside the job that finishes the last one, and when that is done the dictation worker takes it over: the app state goes to Recording, and it is an ordinary dictation.
When the person already stopped it, it ended at that press (with its own 400 ms grace), its text goes to the app that was in front then, and it is transcribed next.
So texts arrive in the order they were said.
Until its turn the pill still shows the last dictation; the start and stop cues play at the presses.

- During the grace, the first recording ends once it reaches 20 ms past the first sound of the second one, by the time the audio was heard, not by when it arrived: what is said across the press is in one or the other, never in neither, and in both only for a few buffers.
  Zeros a Bluetooth headset sends until it is ready are not taken for hearing.
- That wait is short when the audio is not coming: it ends at once when Windows reports the first microphone gone (the second one gone: the ordinary grace), 500 ms after the second microphone opened or its first audio arrived, and 5 s after the stop while the second one is still opening.
- Silence, or a failed write, stops only the recording it happened in, never the one that follows.
  A failed write stops it at once also while it waits.
- A discard while it waits discards that recording only.
  The first one then ends as after an ordinary stop, also when the microphone of the discarded one is still opening.
- One dictation can wait. A third one, or a Transform Selection, is refused with the error cue and "Scribe is still finishing your last dictation."
- While the key of a waiting hold-to-talk dictation is down, the finished text is not pasted yet: a paste first lets go of every key that is held, which would end the recording under the person's finger.
- Quitting keeps a waiting dictation that was already stopped: it stays with its marker, and the next start moves it to `failed/`.

`audio::live_check_end_to_end::a_press_while_the_last_dictation_is_transcribed_starts_the_next_one`, `a_dictation_said_whole_while_the_last_one_is_transcribed_is_finished_after_it`, the tests in `no_sample_lost` (to the sample, on a clock the test moves), `a_waiting_dictation_can_be_discarded`, `a_press_that_cannot_start_says_so`, `quitting_keeps_a_dictation_that_waits_for_its_turn` and `a_paste_waits_while_the_next_dictation_is_held` check this.

## From the press to the first sound

The log says how long the microphone took: "N ms from the start request to the first audio", and, when it starts with exact zeros (a Bluetooth headset), "N ms from the start request to the first sound".
The request is when the hotkey fired: a toggle fires when its key comes up, and Ctrl+Win hold-to-talk 150 to 210 ms after the keys go down, on purpose.
What was said before the first sound is not in the recording.

## Who owns the files

While the writer has its files open, no other process can take them: on Windows no one else may open them to write, and elsewhere the writer holds an exclusive lock on each.
The installed native app and the Tauri app can share the temp folder, so the startup rule below skips any file it can't open the same way.

## A crash

The header of the file being written is brought up to date after each second of saved audio, and when a pause starts being held back, so a file left by a crash or a kill is a valid WAV that ends at most a second before the crash, or, during a pause, with the phrase before it (all but the resampler's last block, under 0.1 s at 48 kHz).
At the next start (`data_hygiene::run_startup_maintenance`), each `<session>.partial.wav` that no running Scribe owns has its header set to everything the file holds and moves into the failed recordings folder (`failed/`), where recordings whose transcription failed are kept, pruned to the newest 20, aged out with the History retention and cleared with the History.
Spool files and files with no audio in them are deleted.
A dictation's finished recording is marked: the writer writes `<session>.pending` (`recording_file::pending_marker`), synced to disk, before it renames `<session>.partial.wav` to `<session>.wav`, so no finished recording of a dictation exists without its marker.
A crash between the two leaves the marker beside the `.partial.wav`, which the next start keeps as above, removing the marker with it.
If the marker cannot be written, it is tried once more; if that fails too, the recording goes on unmarked, with an error in the log naming the session: a recording that was saved is never failed for its marker.
`recording_file::tests::a_marker_that_fails_is_tried_once_more` checks this.
Test clips are never marked, and neither are "Transcribe anyway" copies.
The marker is removed once the dictation's result has reached the person: after the transcript is saved (and pasted), or once "Nothing heard" or silence was decided.
It is also removed when the recording goes to `failed/` or is deleted.
A WAV the dictation could not remove after its result (a voice check still reading it) stays unmarked, a leftover for the sweep.

At the next start, a `<session>.wav` with its marker is an orphan: Scribe quit or crashed between the stop and the result.
It is moved into `failed/` as it is, in the same pass and before the sweep of temp files older than a day, and its marker goes; it is never deleted, even when empty.
Only when it was created and last modified more than 30 minutes before this run's start (`recording_file::ORPHAN_MARGIN`): never a file of this run, whatever its modified time, nor one a Scribe running beside this one (the native and Tauri apps share the folder) is still transcribing; 30 minutes is longer than any transcription and its retry.
A younger orphan is left for a later start; the sweep only takes day-old files, so it can't be swept first.
Every WAV without a marker, including everything older versions leave (`<uuid>.wav` test clips, copies and leftovers, which they never mark), stays with the 24 h sweep exactly as before, so none of it can push a real failed recording out of the newest 20.
A marker whose recording is gone is removed by the same sweep.
A kill after the transcript was saved but before its marker was cleared gives a copy in `failed/` at the next start: a duplicate, the error allowed, where the other way round a note killed before its save would be lost.

With "Save audio" on ("Save audio clips" in the Tauri app), the clip is saved only after the transcript is: the transcript points at `clips/<id>.wav` when it is saved, and only then is the recording moved there.
Until that move the recording stays in the temp folder with its marker, so a kill before the save, or after it but before the move, leaves it for the next start to keep in `failed/`; after the move, the saved row keeps the clip from the orphaned-clip sweep, which deletes only clips nothing points at.
A clip is never on disk without a saved row pointing at it, so the sweep can never take the only copy of a dictation's audio.
When the temp folder and the data folder are on different volumes, the move is a copy to `clips/<id>.copying.wav`, renamed to `<id>.wav` only once whole, then the delete of the recording.
So a copy that fails or a crash halfway through never leaves a truncated file under the clip's name.
A copy that fails is deleted at once; one a crash broke off ends in `.wav` and no row points at it, so the orphaned-clip sweep deletes it once its hour of grace has passed.
A kill between the save and the move leaves the row pointing at a clip that is not there and the audio in `failed/`.
The start that keeps that recording in `failed/` then removes the reference (from History and the Last Transcript Buffer), so the app no longer offers audio that is not there (`dictation::forget_clips_never_moved`).
It runs only at a start that kept an interrupted recording, since that kill always leaves one for a start to keep: a normal start never looks at History.
When it runs it checks every clip reference of a transcript made before this run started, one file check each, since the start that keeps the recording can come long after the kill; transcripts of this run, or of another Scribe sharing the folder whose clip may be moving at that moment, are left alone.
It removes only a reference to a file in `clips/` that is not there: never one whose file exists or can't be checked, and it deletes no file.
When `clips/` itself is not there or can't be read (a data drive unplugged or unreachable), it checks nothing, since every clip would look missing.
The files are checked without the database: it is taken once to list the references and once per missing clip to forget it, so a slow or synced disk never holds up a dictation reading its settings meanwhile.
If the move fails, the row stops pointing at the clip and the recording is removed as it is with clips off; the dictation stays saved.
`dictation::voice_wait_tests::with_clips_on_a_kill_at_any_point_keeps_the_audio` (a kill before the save, after it, halfway through a copy across volumes and before the clear), `a_reference_to_a_clip_never_moved_is_cleared_only_at_a_start_that_kept_one`, `the_repair_checks_the_files_with_the_database_free`, `the_repair_skips_a_clips_folder_it_cannot_reach` and `a_finished_dictation_leaves_one_referenced_clip_only_with_clips_on`; `dictation::engine_tests::a_clip_that_could_not_be_moved_is_forgotten_and_the_text_stays_saved`, `a_clip_copied_across_volumes_appears_only_whole` and `a_broken_off_clip_copy_is_swept`; and `db::tests::clip_references_before_lists_only_older_clips_in_the_folder` check this.
The failed recordings are never written over: a second `<session>.wav` becomes `<session>-1.wav`.
`recording_file::tests::a_finished_recording_never_transcribed_is_kept_at_the_next_start`, `a_file_made_during_this_run_is_never_taken`, `a_dictation_s_finished_recording_is_marked_and_a_test_clip_s_is_not`, `a_crash_between_the_marker_and_the_rename_keeps_the_recording`, `unmarked_files_never_crowd_out_failed_recordings` and `a_failed_recording_is_never_written_over` check this.
So do `dictation::tests::the_marker_follows_the_result`; `dictation::voice_wait_tests::a_dictation_that_finished_leaves_nothing_for_the_next_start`, `a_kill_after_the_save_before_the_clear_keeps_one_copy` and `a_note_killed_before_its_save_is_kept`; and `audio::live_check_end_to_end::a_recording_finished_but_never_transcribed_is_kept_at_the_next_start` and `what_older_versions_leave_is_swept_as_before_not_kept`.
The log line names the folder only by kind when the shell asks for that (`LogPaths::ByKind`, the native shell), and no new log line names a file.

## When the save fails

A dictation whose transcript can't be saved (a database error, a full disk) stays in memory for Paste last (Copy last for a note) until Scribe closes, and the user is told.
When the text was pasted into the person's app, that is all, and the recording is removed as before.
When it was not (a note, a disconnect salvage, the "Save only" and "Copy" output modes, or a paste that was skipped or failed), the recording is moved into `failed/`, so the words outlive the run, and the notice adds "and its recording is kept in Failed recordings."
Only a paste counts: text only on the clipboard is gone at the next copy, as Paste last is at the close.
"Transcribe anyway" is the exception: it works on a copy of the kept "Nothing heard" recording, and when its save fails the copy is deleted and the original stays kept as it was (for this run only, or with the app's data), for another try; it is forgotten only once the text is saved.
A copy in `failed/` would outlive a recording kept for this run only.
History switched off is not a failed save: the Last Transcript Buffer is saved and nothing changes.
`dictation::voice_wait_tests::a_failed_save_of_a_text_not_pasted_keeps_the_recording` (a note and a "Save only" dictation, byte for byte) and `with_history_off_a_dictation_is_saved_and_nothing_is_kept`, `dictation::kept_recording_tests::transcribe_anyway_that_cannot_be_saved_keeps_the_original_and_nothing_in_failed` (kept with the app's data and for this run only), and `dictation::engine_tests::a_dictation_that_could_not_be_saved_says_so_and_stays_for_paste_last` (pasted), `an_unsaved_text_that_was_not_pasted_keeps_its_recording` and `only_a_paste_counts_as_delivered` check this.
The log line names the session and transcript ids only, never a file.

## Quitting

A clean exit while recording (`Core::shutdown`) discards the recording exactly as a cancel does, its files deleted before the shutdown returns.
Only a crash or a kill leaves a partial file, for the next start.

A clean exit while a stop is still waiting for a slow disk does not discard that recording and does not wait for it: the stop already took it out of the audio service, so the shutdown finds nothing recording.
The writer goes on with it; if the process ends first, its `.partial.wav` is left for the crash rule above and moved into `failed/` at the next start.
If the finish completes before the process ends, the dictation goes on to transcribe it with the speech engine already stopped; a transcription that fails moves it into `failed/`, and a process that ends before the transcription leaves `<session>.wav`, which the next start moves there.
`audio::live_check_end_to_end::quitting_while_a_stop_waits_for_the_disk_keeps_the_recording` checks that the shutdown returns while the disk holds the stop, and that after the next start the recording is in `failed/`.

While a dictation is under way (the app not Idle, Ready or Error), a test clip is refused: the stop gives the audio service back before its recording is finished, and a test clip would otherwise record beside it.
A stop with nothing to stop gives nothing, never an earlier recording's result.

## Cancel and too short

A cancel, a silent start ended as a discard, and a recording shorter than the minimum delete the recording's files before the stop returns.
A writer that is busy at that moment can't bring them back: it deletes whatever it still had when it stops.
A "no voice" verdict never deletes a recording: it is kept as the "Nothing heard" recording, as before.

## When the stop fails

A stop that fails (the file could not be finished) drops the recording's incremental session too, since no transcription will collect it.
