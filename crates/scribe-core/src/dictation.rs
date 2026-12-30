use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::{
    app_state::{AppEvent, AppStatus},
    audio::{RecordingResult, RecordingResultStatus},
    backend::BackendState,
    core::Core,
    dictation_state::{OwnedParts, Parts},
    error::CommandError,
    events::CoreEvent,
    host::Host,
    incremental::{self, SessionHandle},
    model_manager,
    output::{self, OutputResult},
    recording_file,
    selection_transform::CapturedSelection,
    settings::{AppSettings, Language},
    transcript::{Transcript, TranscriptOrigin},
    usage_stats::Finishing,
    voice::{Verdict, VoiceDetector},
    whisper::{WhisperRequest, WhisperTranscription},
};

/// How long the app stays in Error before self-healing back to Idle.
const ERROR_RECOVERY_DELAY: Duration = Duration::from_secs(5);

/// Info-toast message for a dictation that produced no text.
pub(crate) const EMPTY_DICTATION_MESSAGE: &str = "Nothing heard, so there is no text to insert.";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DictationStatus {
    Saved,
    /// Transcribed (and pasted, if the output mode pastes) but the database
    /// save failed; the text is held in memory for Paste last.
    NotSaved,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationSaveFailedPayload {
    pub transcript_id: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationResult {
    pub session_id: String,
    pub status: DictationStatus,
    pub transcript: Transcript,
    pub model_id: String,
    pub duration_ms: u64,
    pub transcription_latency_ms: u32,
}

/// Transcribes a finished recording. Returns Ok(None) when the recording was
/// valid but Whisper heard nothing (a benign outcome: the app returns to
/// Idle and "scribe:dictation-empty" is emitted, no transcript is
/// saved). On any error, the state machine is never left stranded in
/// Transcribing: it fails over to Error, which self-heals to Idle.
pub fn transcribe_recording(
    core: &Core,
    recording: RecordingResult,
) -> Result<Option<DictationResult>, CommandError> {
    transcribe_recording_at(core, recording, None)
}

/// [`transcribe_recording`] for a recording the user stopped at
/// `stop_requested` (the key press), which the logged stop-to-paste time is
/// measured from.
pub(crate) fn transcribe_requested_recording(
    core: &Core,
    recording: RecordingResult,
    stop_requested: Instant,
) -> Result<Option<DictationResult>, CommandError> {
    transcribe_recording_at(core, recording, Some(stop_requested))
}

fn transcribe_recording_at(
    core: &Core,
    recording: RecordingResult,
    stop_requested: Option<Instant>,
) -> Result<Option<DictationResult>, CommandError> {
    // Take ownership of the incremental session (if any) up front so it is
    // consumed exactly once, whatever happens below. The recording has ended
    // now, which anchors the transcription latency measurement.
    let stops = Stops {
        recording_ended: Instant::now(),
        requested: stop_requested,
    };
    let incremental = core.backend().incremental().take(&recording.session_id);

    let result = transcribe_recording_checked(core, &recording, incremental, stops);
    // For all-day listening, which holds back what it heard meanwhile.
    match &result {
        Ok(Some(done)) => core.backend().reports().saved(&recording, &done.transcript),
        Ok(None) | Err(_) => core.backend().reports().gone(&recording.session_id),
    }
    // The dictation is done with its model. If another one was chosen
    // meanwhile, load it now, so the next dictation starts warm.
    crate::session_model::global().release(&recording.session_id);
    core.warm_transcriber().load_if_kept();
    // A transform recording that failed before reaching the transform engine
    // still holds the captured selection; dropping it restores the clipboard.
    if recording.is_transform {
        core.backend().discard_pending_transform();
    }
    if result.is_err() {
        // Whatever failed (validation, model lookup, whisper, the database),
        // a Transcribing state must not be stranded: fail over to Error,
        // which self-heals back to Idle. No-op when already past
        // Transcribing.
        transition_after_failure(Parts::of(core));
    }
    result
}

/// When a dictation stopped: when its recording ended (transcription starts),
/// and when the user asked it to stop (`None`: it stopped on its own).
#[derive(Clone, Copy)]
struct Stops {
    recording_ended: Instant,
    requested: Option<Instant>,
}

fn transcribe_recording_checked(
    core: &Core,
    recording: &RecordingResult,
    incremental: Option<SessionHandle>,
    stops: Stops,
) -> Result<Option<DictationResult>, CommandError> {
    validate_recording_result(recording)?;
    let wav_path = PathBuf::from(recording.wav_path.as_deref().ok_or_else(|| {
        CommandError::new(
            "recording_wav_missing",
            "Recording completed but did not include a WAV path. Record again.",
        )
    })?);
    let cleanup = WavCleanup::new(wav_path.clone());

    // A "Nothing heard" recording kept for one run only (History or audio
    // saving is off) lasts until the next dictation ends. "Transcribe
    // anyway" (`forced`) works on a copy of it and forgets it itself.
    if !recording.forced {
        crate::nothing_heard::forget_this_run(core.backend().dirs());
    }

    // The microphone sent nothing but exact zeros from start to stop: there
    // is nothing to transcribe, and "Nothing heard" would hide the cause.
    // This is the only "heard nothing" case that plays the error cue.
    // (A disconnect mid-recording already told the user what happened.)
    if recording.digital_silence && !recording.disconnected {
        log::warn!(
            "Session {} was digital silence from start to stop ({} ms); not transcribing it",
            recording.session_id,
            recording.duration_ms
        );
        if let Some(handle) = incremental {
            handle.cancel();
        }
        cleanup.remove();
        finish_silent_recording(Parts::of(core));
        return Ok(None);
    }

    // The microphone went away mid-recording after sending nothing but exact
    // zeros, and the user was already told (`audio::finish_lost_microphone`):
    // nothing was said, so there is nothing to keep. Anything else goes on
    // to be transcribed and saved, never dropped here: Scribe never throws
    // away words that may have been said.
    if recording.disconnected && recording.digital_silence {
        log::info!(
            "Session {} lost its microphone before any sound; nothing to transcribe",
            recording.session_id
        );
        if let Some(handle) = incremental {
            handle.cancel();
        }
        cleanup.remove();
        transition_after_empty(Parts::of(core));
        return Ok(None);
    }

    // Is there speech at all? Neither the voice detector nor the loudness
    // gate finding any means the room, a click or a breath: the speech model
    // would write its words for silence ("Thank you."), so it doesn't run.
    // The audio is kept, never deleted, for "Transcribe anyway".
    // When the loudness gate passes the model runs either way, so the
    // detector runs beside it and only decides whether the model's words for
    // silence are typed: only such text waits for it. When the gate fails,
    // the detector alone decides whether the model runs at all.
    let verdict = if recording.forced {
        PendingVerdict::Known(Verdict::Speech)
    } else {
        speech_verdict(core, &wav_path)
    };
    if matches!(verdict, PendingVerdict::Known(Verdict::NoSpeech)) {
        log::info!(
            "No voice in session {} ({} ms); not transcribing it",
            recording.session_id,
            recording.duration_ms
        );
        if let Some(handle) = incremental {
            handle.cancel();
        }
        let kept = keep_nothing_heard(core, recording, &wav_path, &cleanup);
        transition_after_empty(Parts::of(core));
        nothing_heard(Parts::of(core), kept);
        return Ok(None);
    }

    let result = transcribe_recording_inner(
        core,
        recording,
        wav_path.clone(),
        incremental,
        stops,
        verdict,
        &cleanup,
    );
    match &result {
        Ok(_) => {
            #[cfg(test)]
            killed_at(core.backend(), KillAt::BeforeClear);
            cleanup.remove()
        }
        // "Transcribe anyway" works on a temp copy of the kept recording,
        // which stays kept: the copy goes, and nothing lands in `failed/`
        // (which would outlive a recording kept for this run only).
        Err(_) if recording.forced => cleanup.remove(),
        Err(error) => {
            // Transcription failed (e.g. the whisper server AND its whisper-cli
            // fallback were both unavailable, or the model is corrupt). Deleting
            // the temp WAV here — the only copy of what the user just said —
            // makes a transient failure unrecoverable.
            keep_failed_recording(
                &core.backend().dirs().data_dir,
                &wav_path,
                &recording.session_id,
                &error.message,
                &cleanup,
            );
        }
    }
    result
}

/// Keeps the recording of a failed dictation in the `failed/` folder, where
/// it can be recovered. When it cannot be moved there it stays where it is
/// with its marker, for a later start to keep: it is never deleted.
fn keep_failed_recording(
    data_dir: &Path,
    wav_path: &Path,
    session_id: &str,
    reason: &str,
    cleanup: &WavCleanup,
) {
    if !quarantine_failed_recording(data_dir, wav_path, session_id, reason) && wav_path.exists() {
        log::warn!(
            "Session {session_id}: the recording could not join the failed recordings; it stays in the temp folder for a later start"
        );
        cleanup.spare();
    }
}

/// How many quarantined failed recordings to keep before pruning the oldest, so
/// a run of failures cannot grow the `failed/` folder without bound.
const MAX_FAILED_RECORDINGS: usize = 20;

/// Best-effort: moves a failed dictation's WAV out of the temp dir into a
/// `failed/` quarantine folder under app-data, so the audio survives a
/// transient transcription failure instead of being deleted. Returns true when
/// the clip was preserved, false on any problem (the caller leaves it where it
/// is). Never errors and never affects the dictation result.
fn quarantine_failed_recording(
    data_dir: &Path,
    wav_path: &Path,
    session_id: &str,
    reason: &str,
) -> bool {
    if !wav_path.exists() {
        // An earlier step (e.g. the success-path clip move) already consumed
        // the WAV; there is nothing left to preserve.
        return false;
    }
    let dir = data_dir.join("failed");
    if let Err(error) = fs::create_dir_all(&dir) {
        log::warn!(
            "Could not create failed-recording folder {}: {}",
            dir.display(),
            error
        );
        return false;
    }
    let target = free_failed_name(&dir, session_id);
    // fs::rename cannot cross volumes (the temp dir may live on a different one
    // than app data), so fall back to copy + delete, exactly like
    // move_into_clip.
    let preserved = if fs::rename(wav_path, &target).is_ok() {
        true
    } else if fs::copy(wav_path, &target).is_ok() {
        let _ = fs::remove_file(wav_path);
        true
    } else {
        false
    };
    if preserved {
        // Kept: no longer waiting for a result.
        recording_file::clear_pending(wav_path, session_id);
        log::warn!(
            "Transcription failed ({}); kept the recording at {} so the audio is not lost (recoverable from disk).",
            reason,
            target.display()
        );
        prune_failed_recordings(&dir, MAX_FAILED_RECORDINGS);
    }
    preserved
}

/// Where a failed recording of `session_id` goes in `dir`: `<session>.wav`,
/// or, when one is already there (the same session kept twice), the next
/// free `<session>-N.wav`, so a kept recording is never written over.
fn free_failed_name(dir: &Path, session_id: &str) -> PathBuf {
    (0..)
        .map(|n| match n {
            0 => dir.join(format!("{session_id}.wav")),
            n => dir.join(format!("{session_id}-{n}.wav")),
        })
        .find(|target| !target.exists())
        .expect("a free name")
}

/// Moves a recording into the same `failed/` folder (renamed, or copied and
/// then deleted across volumes) and prunes the folder the same way, logging
/// nothing: the caller says what happened, naming the folder as its
/// `LogPaths` allow. For a recording that could not be finished or was left
/// by a crash (`recording_file`). Returns where it went.
pub(crate) fn move_to_failed_recordings(
    data_dir: &Path,
    wav_path: &Path,
    session_id: &str,
) -> std::io::Result<PathBuf> {
    let dir = data_dir.join("failed");
    fs::create_dir_all(&dir)?;
    let target = free_failed_name(&dir, session_id);
    if fs::rename(wav_path, &target).is_err() {
        fs::copy(wav_path, &target)?;
        let _ = fs::remove_file(wav_path);
    }
    // Kept: no longer waiting for a result.
    recording_file::clear_pending(wav_path, session_id);
    prune_failed_recordings(&dir, MAX_FAILED_RECORDINGS);
    Ok(target)
}

/// Moves the recording `wav` of a dictation whose text could not be saved
/// and never reached the person's app into the failed recordings. Returns
/// whether it is there; when it is not, the caller's cleanup deals with it
/// as before. Logs the session and transcript ids only, never a path.
fn keep_unsaved_recording(
    state: &BackendState,
    wav: &Path,
    session_id: &str,
    transcript_id: &str,
) -> bool {
    if !wav.is_file() {
        return false;
    }
    match move_to_failed_recordings(&state.dirs().data_dir, wav, session_id) {
        Ok(_) => {
            log::warn!(
                "Session {session_id}: transcript {transcript_id} was not saved and not pasted; its recording is kept with the failed recordings"
            );
            true
        }
        Err(error) => {
            log::warn!(
                "Session {session_id}: transcript {transcript_id} was not saved, and its recording could not be kept with the failed recordings ({})",
                error.kind()
            );
            false
        }
    }
}

/// Whether a dictation's text reached the person's app: pasted (copied and
/// pasted included). Copied only, or left on the clipboard because the
/// paste was skipped, does not count: the clipboard is gone at the next
/// copy, so an unsaved text there is as fragile as Paste last. Nor does a
/// voice: no one has its words yet.
fn pasted(outcome: &Result<Option<OutputResult>, CommandError>) -> bool {
    matches!(outcome, Ok(Some(result))
        if result.pasted && result.action != crate::output::OutputAction::PasteAudio)
}

/// Whether the recording itself was pasted, in place of its text.
fn pasted_as_audio(outcome: &Result<Option<OutputResult>, CommandError>) -> bool {
    matches!(outcome, Ok(Some(result))
        if result.pasted && result.action == crate::output::OutputAction::PasteAudio)
}

/// Best-effort: keeps only the newest `keep` WAVs in `dir`, deleting older ones
/// by modified time. Silent on any error.
fn prune_failed_recordings(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut wavs: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("wav") {
                return None;
            }
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, path))
        })
        .collect();
    if wavs.len() <= keep {
        return;
    }
    // Oldest first, then drop everything beyond the newest `keep`.
    wavs.sort_by_key(|(modified, _)| *modified);
    let remove_count = wavs.len() - keep;
    for (_, path) in wavs.into_iter().take(remove_count) {
        let _ = fs::remove_file(path);
    }
}

fn transcribe_recording_inner(
    core: &Core,
    recording: &RecordingResult,
    wav_path: PathBuf,
    incremental: Option<SessionHandle>,
    stops: Stops,
    verdict: PendingVerdict,
    cleanup: &WavCleanup,
) -> Result<Option<DictationResult>, CommandError> {
    let parts = Parts::of(core);
    let host = core.host().as_ref();
    let state = core.backend();
    let settings = state.db()?.get_settings()?;
    let (model_id, model_path) = {
        let db = state.db()?;
        model_manager::session_model_path(host, &db, &recording.session_id)?
    };
    let language = whisper_language(&settings.language);

    let whisper_result = match incremental.and_then(|handle| {
        collect_incremental_transcription(host, recording, handle, stops.recording_ended)
    }) {
        Some(assembled) => Ok(assembled),
        None => {
            // Whether to run the model at all was decided before
            // (`speech_verdict`).
            log::info!(
                "Transcription started for session {} (model {}, recording {} ms)",
                recording.session_id,
                model_id,
                recording.duration_ms
            );
            // The warm whisper-server transcriber falls back to whisper-cli
            // internally when the server path is unavailable.
            core.warm_transcriber()
                .transcribe(WhisperRequest::for_settings(
                    &model_id,
                    model_path,
                    wav_path.clone(),
                    &settings,
                ))
        }
    };

    let whisper_result = match whisper_result {
        Ok(result) => result,
        Err(error) => {
            log::error!(
                "Transcription failed for session {} (model {}): {}",
                recording.session_id,
                model_id,
                error.message
            );
            // The Err propagates to transcribe_recording, which
            // performs the Transcribing -> Error failover.
            return Err(error);
        }
    };

    log::info!(
        "Transcription finished for session {} (model {}, latency {} ms)",
        recording.session_id,
        model_id,
        whisper_result.latency_ms
    );

    // Apply the user's deterministic "say X -> get Y" replacements to the final
    // Whisper text. Both the incremental and full-clip paths land in
    // `whisper_result.text`, so doing it here covers both. (The file-transcribe
    // path is intentionally left untouched.) An empty replacements list returns
    // the text unchanged.
    let replacements = core.replacements().current().rows;
    let mut usage = Finishing::new(&settings);
    let final_text = usage.replace(&whisper_result.text, &replacements);

    // Unsure whether anyone spoke (the voice detector and the loudness gate
    // disagree, or the detector couldn't run), and the model wrote only its
    // usual words for silence ("Thank you."): not typed, not saved. The audio
    // is kept for "Transcribe anyway", in case those words were said. Only
    // such text waits for a voice detector still running.
    if verdict.holds_back(&whisper_result.text, &recording.session_id, cleanup) {
        log::info!(
            "Session {}: unsure of a voice and the model wrote only its words for silence ({} chars); not typing it",
            recording.session_id,
            whisper_result.text.trim().len()
        );
        if recording.is_transform {
            core.backend().discard_pending_transform();
        }
        let kept = keep_nothing_heard(core, recording, &wav_path, cleanup);
        transition_after_empty(parts);
        nothing_heard(parts, kept);
        return Ok(None);
    }

    // A voice Transform Selection recording: the transcribed text is the user's
    // spoken *instruction*, not dictation. Route it to the transform engine —
    // rewrite the selection captured when the recording started, paste it back
    // in place — and skip the normal save / paste path entirely.
    if recording.is_transform {
        return finish_selection_transform(core, &settings, &final_text);
    }

    // Empty or whitespace-only text is a benign outcome, not an error (e.g.
    // the user tapped the toggle hotkey on and immediately off). Both the
    // incremental path (whose assembled text lands in `whisper_result`, or
    // which fell back to the full clip) and the full-clip path funnel through
    // this single check. Nothing is saved; the previous Last Transcript
    // Buffer is preserved.
    let Some(mut transcript) = Transcript::new_last_buffer(
        final_text,
        Some(recording.duration_ms.min(u32::MAX as u64) as u32),
        Some(model_id.clone()),
        Some(language),
    ) else {
        log::info!(
            "Transcription empty for session {} (model {}): nothing heard, returning to Idle",
            recording.session_id,
            model_id
        );
        let kept = keep_nothing_heard(core, recording, &wav_path, cleanup);
        transition_after_empty(parts);
        nothing_heard(parts, kept);
        return Ok(None);
    };

    transcript.output_mode = Some(settings.output_mode.clone());
    transcript.paste_method = Some(settings.paste_method.clone());
    transcript.transcription_latency_ms = Some(whisper_result.latency_ms);
    transcript.is_note = recording.is_note;
    transcript.origin = Some(TranscriptOrigin::Spoken);
    if let Some(times) = recording.times {
        transcript.started_at = Some(times.started_at);
        transcript.stopped_at = Some(times.stopped_at);
        transcript.utc_offset_minutes = Some(times.utc_offset_minutes);
    }

    // The transcript points at its clip, `clips/<id>.wav`, from the start,
    // but the recording moves there only after the save
    // (`save_and_announce`): until a saved row points at the clip, the WAV
    // stays in the temp folder with its marker, so a kill at any point
    // leaves it for the next start to keep in `failed/`, never an
    // unreferenced clip for the orphaned-clip sweep to delete. A clip
    // failure must never fail the dictation itself. "Transcribe anyway"
    // saves a clip only when the recording was kept with the app's data
    // (History and audio clips on when it was recorded and now): a
    // recording kept for this run only must not come back as a clip the
    // Last Transcript Buffer points at, which would outlive a restart.
    let clip_source =
        (settings.save_audio_clips && clip_allowed(recording, state.dirs())).then(|| {
            let target = clip_path(state.dirs(), &transcript.id);
            transcript.audio_path = Some(target.to_string_lossy().into_owned());
            wav_path.as_path()
        });

    // Before the state reads Ready: the pill would hide while the person
    // still talks into the held one.
    let output_follows = !transcript.is_note && !recording.disconnected && !recording.forced;
    if output_follows {
        state.next_dictation().wait_while_held();
    }
    transition_after_success(parts);

    // Paste first, then save: the user is waiting at the cursor, and a failed
    // save (disk full, database error) must never also cost them the text.
    // Output fires exactly once here, on the final assembled transcript, never
    // per partial. Notes are for the archive, not the cursor: never auto-paste
    // them. A disconnect salvage is likewise saved (below) but never pasted:
    // the mic died on dead air, so auto-pasting would dump Whisper's silence
    // hallucinations into the focused app. It's in History; Paste-Last can
    // recover it if the user really did say something before the drop.
    // "Transcribe anyway" (`forced`) is not pasted either: the user is in
    // Scribe's own window, or long past where they meant to type it.
    let mut delivered = false;
    let voice = crate::send_voice::take(core, &recording.session_id)
        .then_some(clip_source.map_or(output::Voice::NotKept, output::Voice::Recording));
    if output_follows {
        usage.before_output(state);
        let outcome = output::handle_transcription_output(core, &transcript, &settings, voice);
        usage.after_output(&outcome);
        if matches!(outcome, Ok(Some(_))) {
            log_stop_to_paste(&recording.session_id, stops);
        }
        delivered = pasted(&outcome);
        if pasted_as_audio(&outcome) {
            state.reports().pasted_audio(&recording.session_id);
        }
        settle_output(&transcript, outcome);
    }
    // Before the save announces the dictation, which has the windows read it.
    let app = usage.count(core, &transcript);
    // The recording's marker stays until the caller's `cleanup.remove()`,
    // after the save: a kill before it gives a copy in the failed
    // recordings at the next start, never a note or salvage lost.
    #[cfg(test)]
    killed_at(state, KillAt::BeforeSave);

    let result = save_and_announce(
        state,
        host,
        || core.note_sync().notify(),
        &settings,
        recording,
        transcript,
        clip_source,
        // "Transcribe anyway" works on a copy of a recording that stays
        // kept (`transcribe_nothing_heard` keeps it when the save fails):
        // the copy must not outlive a recording kept for this run only.
        (!delivered && !recording.forced).then_some(wav_path.as_path()),
        model_id,
        whisper_result.latency_ms,
    );
    crate::usage_stats::name_app(state, app);
    Ok(Some(result))
}

/// Logs how long the user waited for the text: from the stop key press (the
/// stop grace, the end of the recording, transcription, the speech check when
/// it was waited for, and the paste with its clipboard settle) to the text
/// being pasted or copied. A dictation that stopped on its own (silence
/// auto-stop, the time limit, a lost microphone) is measured from when its
/// recording ended. Never logs the text.
fn log_stop_to_paste(session_id: &str, stops: Stops) {
    let ms = |since: Instant| since.elapsed().as_millis();
    match stops.requested {
        Some(requested) => log::info!(
            "Session {session_id}: {} ms stop-to-paste (from the stop request; {} ms after the recording ended)",
            ms(requested),
            ms(stops.recording_ended)
        ),
        None => log::info!(
            "Session {session_id}: {} ms recording-end-to-paste (stopped on its own)",
            ms(stops.recording_ended)
        ),
    }
}

/// Closes the output step of a dictation. A failed output is never fatal to
/// the dictation (the save still follows). The output functions already
/// announced the failure (`scribe:output-failed`) on every error path, so this
/// only logs it; announcing again would show the user two identical errors.
fn settle_output(transcript: &Transcript, outcome: Result<Option<OutputResult>, CommandError>) {
    if let Err(error) = outcome {
        log::debug!(
            "Output of transcript {} failed ({}); already announced",
            transcript.id,
            error.code
        );
    }
}

/// Saves a finished dictation (to History, or as a note) and tells the
/// interface: `scribe:dictation-transcribed` when it saved, or
/// `scribe:dictation-save-failed` when it did not (the text stays reachable
/// for Paste last). A saved dictation also wakes the GitHub backup
/// (`notify_sync`) when the backup that covers it is on.
///
/// `clip_source`, when given, is the recording to move into the clip
/// `transcript.audio_path` already names: moved only once the saved row
/// points at it ([`keep_clip`]), and never when the save fails.
///
/// `undelivered`, when given, is the recording of a text that did not reach
/// the person's app (a note, a disconnect salvage, a paste that did not
/// happen): when the save fails it is moved into the failed recordings, so
/// the words outlive Paste last, which lasts only until Scribe closes. A
/// pasted text's recording goes as before, and so does the copy "Transcribe
/// anyway" works on, whose original stays kept.
#[allow(clippy::too_many_arguments)]
fn save_and_announce(
    state: &BackendState,
    host: &dyn Host,
    notify_sync: impl FnOnce(),
    settings: &AppSettings,
    recording: &RecordingResult,
    mut transcript: Transcript,
    clip_source: Option<&Path>,
    undelivered: Option<&Path>,
    model_id: String,
    transcription_latency_ms: u32,
) -> DictationResult {
    let save_result = state.db().and_then(|db| {
        if transcript.is_note {
            db.save_note_transcript(&transcript)
        } else {
            db.save_last_transcript_with_history(&transcript, settings.history_enabled)
        }
    });
    if let Err(error) = save_result {
        log::error!(
            "Could not save transcript {} ({}): {}",
            transcript.id,
            error.code,
            error.message
        );
        // No row points at the clip, so the recording was never moved
        // there: it is kept below, or the caller's cleanup deals with it as
        // before.
        transcript.audio_path = None;
        let kept = undelivered.is_some_and(|wav| {
            keep_unsaved_recording(state, wav, &recording.session_id, &transcript.id)
        });
        // Keep it reachable for Paste last until a later save succeeds.
        state.set_unsaved_last_transcript(Some(transcript.clone()));
        let last = if transcript.is_note {
            "Copy last"
        } else {
            "Paste last"
        };
        host.emit(CoreEvent::DictationSaveFailed(DictationSaveFailedPayload {
            transcript_id: transcript.id.clone(),
            message: if kept {
                format!(
                    "Scribe couldn't save this dictation to History. {last} still has it until you close Scribe, and its recording is kept in Failed recordings."
                )
            } else {
                format!(
                    "Scribe couldn't save this dictation to History. {last} still has it until you close Scribe."
                )
            },
        }));
        return DictationResult {
            session_id: recording.session_id.clone(),
            status: DictationStatus::NotSaved,
            transcript,
            model_id,
            duration_ms: recording.duration_ms,
            transcription_latency_ms,
        };
    }
    if let Some(source) = clip_source {
        keep_clip(state, source, &mut transcript);
    }
    state.set_unsaved_last_transcript(None);
    // The save trimmed History to its retention windows; a saved "Nothing
    // heard" recording follows the audio's while Scribe runs.
    crate::nothing_heard::expire(state.dirs(), settings.retention_windows().dictation_audio);

    // A saved transcript flows to GitHub automatically when a relevant backup
    // is on: notes go to the curated notes log (github_sync_enabled), and
    // ordinary dictations go to the transcript backup
    // (github_sync_all_transcripts). The worker debounces and uploads off this
    // thread, so it never delays the dictation result; it re-checks the settings
    // itself and runs only the backups that apply.
    let backup_on = if transcript.is_note {
        settings.github_sync_enabled
    } else {
        settings.github_sync_all_transcripts
    };
    if backup_on {
        notify_sync();
    }

    let result = DictationResult {
        session_id: recording.session_id.clone(),
        status: DictationStatus::Saved,
        transcript: transcript.clone(),
        model_id,
        duration_ms: recording.duration_ms,
        transcription_latency_ms,
    };

    host.emit(CoreEvent::DictationTranscribed(result.clone()));
    // The save may have deleted recordings: past the window, or with History
    // off the last dictation's. Also the next try at a copy that was open.
    crate::data_hygiene::sweep_voice_files(state);
    result
}

/// Completes a voice Transform Selection: the `instruction` is the transcribed
/// spoken command; the selection was captured (and stashed on `BackendState`)
/// when the recording started. Runs the local-LLM transform and pastes the
/// result over the still-active selection. Nothing is saved as a transcript and
/// the normal dictation output never runs. The state machine always leaves
/// Transcribing (success or a toasted, recoverable failure — never a wedged
/// Error for a routine LLM miss).
fn finish_selection_transform(
    core: &Core,
    settings: &AppSettings,
    instruction: &str,
) -> Result<Option<DictationResult>, CommandError> {
    finish_selection_transform_in(Parts::of(core), settings, instruction, |text, captured| {
        core.backend().next_dictation().wait_while_held();
        let output = crate::selection_transform::apply_result(core, text, captured)?;
        crate::usage_stats::count_transform(core.backend(), settings);
        Ok(output)
    })
}

/// [`finish_selection_transform`] over the parts; `apply` pastes the
/// transformed text over the captured selection.
fn finish_selection_transform_in(
    parts: Parts,
    settings: &AppSettings,
    instruction: &str,
    apply: impl FnOnce(&str, CapturedSelection) -> Result<OutputResult, CommandError>,
) -> Result<Option<DictationResult>, CommandError> {
    let state = parts.backend;

    let Some(captured) = state.take_pending_transform() else {
        log::warn!("Transform recording finished but no selection was captured.");
        transition_after_empty(parts);
        crate::selection_transform::announce_failed(
            parts.host.as_ref(),
            "No selected text was captured. Highlight text, then trigger Transform Selection.",
        );
        return Ok(None);
    };

    let outcome = crate::selection_transform::ensure_enabled(settings)
        .and_then(|()| {
            crate::selection_transform::transform(
                &captured.selection,
                instruction,
                &settings.notes_analysis_endpoint,
                &settings.notes_analysis_model,
            )
        })
        .and_then(|text| apply(&text, captured).map(|_| text));

    // Done either way: return to Idle. A failure toasts rather than parking the
    // app in Error, since a missed LLM call is routine and recoverable.
    match outcome {
        Ok(text) => {
            transition_after_success(parts);
            log::info!("Selection transform applied ({} chars).", text.len());
            parts.host.emit(CoreEvent::SelectionTransformed(text));
        }
        Err(error) => {
            transition_after_empty(parts);
            log::warn!("Selection transform failed ({})", error.code);
            crate::selection_transform::announce_failed(parts.host.as_ref(), &error.message);
        }
    }
    Ok(None)
}

/// Waits (bounded) for the incremental coordinator's assembled text and turns
/// it into the dictation transcription, with the latency measured from stop.
/// Returns None whenever the full-clip transcription path should run instead;
/// by the time None is returned the coordinator has definitively finished,
/// failed, or been cancelled, so the fallback never races a segment job for
/// the WarmTranscriber (which is serialized internally anyway).
fn collect_incremental_transcription(
    host: &dyn Host,
    recording: &RecordingResult,
    handle: SessionHandle,
    stopped: Instant,
) -> Option<WhisperTranscription> {
    match handle.wait(incremental::RESULT_TIMEOUT) {
        Ok(assembled) if !assembled.text.is_empty() => {
            let latency_ms = stopped.elapsed().as_millis().min(u32::MAX as u128) as u32;
            log::info!(
                "Incremental transcription assembled {} segment(s) for session {} ({} ms recording-end-to-text; the stop grace before it and the output after it are in stop-to-paste)",
                assembled.segments,
                recording.session_id,
                latency_ms
            );
            incremental::emit_partial_transcript(
                host,
                &recording.session_id,
                &assembled.text,
                assembled.segments,
                true,
            );
            Some(WhisperTranscription {
                text: assembled.text,
                latency_ms,
            })
        }
        Ok(_) => {
            // Zero segments produced any text (e.g. speech never crossed the
            // segmenter threshold): let the full clip decide.
            log::warn!(
                "Incremental transcription produced no text for session {}; falling back to full-clip transcription",
                recording.session_id
            );
            None
        }
        Err(reason) => {
            log::warn!(
                "Incremental transcription unavailable for session {} ({}); falling back to full-clip transcription",
                recording.session_id,
                reason
            );
            // On timeout the coordinator may still be working: tell it to
            // discard everything before the fallback transcription starts.
            handle.cancel();
            None
        }
    }
}

fn validate_recording_result(recording: &RecordingResult) -> Result<(), CommandError> {
    if !matches!(
        recording.status,
        RecordingResultStatus::Completed | RecordingResultStatus::TimedOut
    ) {
        return Err(CommandError::new(
            "recording_not_transcribable",
            "Only completed or timed-out recordings with a WAV file can be transcribed.",
        ));
    }

    if recording
        .wav_path
        .as_deref()
        .unwrap_or_default()
        .trim()
        .is_empty()
    {
        return Err(CommandError::new(
            "recording_wav_missing",
            "Recording completed but did not include a WAV path. Record again.",
        ));
    }

    Ok(())
}

/// The `--language` argument whisper.cpp expects for the selected language:
/// the stored ISO-639-1 code, or "auto" for auto-detection. An empty/blank
/// stored value falls back to "auto" so whisper never receives an empty arg.
pub(crate) fn whisper_language(language: &Language) -> String {
    let code = language.code().trim();
    if code.is_empty() {
        crate::settings::LANGUAGE_AUTO.to_string()
    } else {
        code.to_string()
    }
}

fn transition_after_success(parts: Parts) {
    transition_if_transcribing(parts, AppEvent::TranscriptionSucceeded);
}

fn transition_after_failure(parts: Parts) {
    transition_if_transcribing(parts, AppEvent::TranscriptionFailed);
}

fn transition_after_empty(parts: Parts) {
    transition_if_transcribing(parts, AppEvent::TranscriptionEmpty);
}

fn transition_if_transcribing(parts: Parts, event: AppEvent) {
    let state = parts.backend;
    let Ok(snapshot) = state.app_state().map(|state| state.snapshot()) else {
        return;
    };

    if snapshot.status != AppStatus::Transcribing {
        return;
    }

    let Ok(snapshot) = state.transition_app_state(event) else {
        return;
    };

    if snapshot.status == AppStatus::Error {
        // Error must never wedge the app: schedule the return to Idle.
        schedule_error_recovery(parts.to_owned(), snapshot.updated_at);
    }

    parts.publish(&snapshot);
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationEmptyPayload {
    pub message: String,
    /// The recording was kept (`crate::nothing_heard`): the notice offers
    /// "Transcribe anyway". Left out when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub recoverable: bool,
}

/// Tells the frontend that a dictation finished without producing any text,
/// so it can show a gentle info toast instead of an error. On its own (a
/// quick tap too short to transcribe) no sound beyond the stop cue.
pub(crate) fn emit_dictation_empty(parts: Parts) {
    emit_nothing_heard(parts, false);
}

fn emit_nothing_heard(parts: Parts, recoverable: bool) {
    parts
        .host
        .emit(CoreEvent::DictationEmpty(DictationEmptyPayload {
            message: EMPTY_DICTATION_MESSAGE.to_string(),
            recoverable,
        }));
}

/// A dictation from a working microphone heard no speech (the detector found
/// none, or the transcript came back empty): the gentle "Nothing heard"
/// notice and the stop cue that already played, no error cue. The error cue
/// is reserved for a microphone that is really off (see `finish_silent_recording`).
/// `recoverable`: the audio was kept and can be transcribed anyway.
fn nothing_heard(parts: Parts, recoverable: bool) {
    emit_nothing_heard(parts, recoverable);
}

/// The speech check's verdict, or the check still running beside the model.
enum PendingVerdict {
    Known(Verdict),
    /// The loudness gate passed; the detector runs on its own thread.
    Running(RunningCheck),
}

/// A speech check running on its own thread.
struct RunningCheck {
    handle: thread::JoinHandle<Verdict>,
    /// Stops its voice detector at once.
    cancel: Arc<AtomicBool>,
    /// Set when nobody waits for its answer any more: it then logs quietly.
    unused: Arc<AtomicBool>,
    /// Where it goes when nobody waits for it (the dictation worker's).
    late: Arc<crate::voice::LateChecks>,
}

impl PendingVerdict {
    /// Whether the model's `text` is held back ([`Verdict::holds_back`]).
    /// Waits for a detector that still runs only when its answer could hold
    /// `text` back (`text` is one of the model's words for silence); any
    /// other text goes on at once. The check is then handed to `cleanup`,
    /// which, once the dictation is done with the recording, leaves it to a
    /// reaper (`LateCheck::reap`): it finishes within its time limit
    /// (`voice::DETECTOR_TIMEOUT`), its answer is only logged, and it can no
    /// longer change what is typed or saved.
    fn holds_back(self, text: &str, session_id: &str, cleanup: &WavCleanup) -> bool {
        match self {
            PendingVerdict::Known(verdict) => verdict.holds_back(text),
            // `Running` only starts once the loudness gate passed.
            PendingVerdict::Running(check) if !Verdict::may_hold_back(true, text) => {
                if !check.handle.is_finished() {
                    log::info!(
                        "Session {session_id}: the text cannot be words for silence; not waiting for the speech check"
                    );
                }
                check.unused.store(true, Ordering::SeqCst);
                cleanup.after_late_check(LateCheck {
                    check,
                    session_id: session_id.to_string(),
                });
                false
            }
            PendingVerdict::Running(check) => check
                .handle
                .join()
                .unwrap_or_else(|_| {
                    log::warn!(
                        "The speech check stopped unexpectedly; deciding without the detector"
                    );
                    Verdict::from_signals(None, true)
                })
                .holds_back(text),
        }
    }
}

/// The two signals' verdict on the 16 kHz WAV the model would read. A
/// detector that can't run (not bundled, failed, too slow) leaves the
/// loudness gate to decide, made safe by the silence-words check. When the
/// gate passes, the detector runs on its own thread while the model runs.
fn speech_verdict(core: &Core, wav: &Path) -> PendingVerdict {
    let started = Instant::now();
    let gate = crate::audio::wav_has_speech(wav);
    let answer = test_voice_detector(core);
    #[cfg(test)]
    let hold = core
        .backend()
        .test_voice_detector_hold
        .lock()
        .ok()
        .and_then(|mut hold| hold.take());
    let cancel = Arc::new(AtomicBool::new(false));
    let unused = Arc::new(AtomicBool::new(false));
    let vad = crate::voice::SileroVad::bundled(core.host().as_ref())
        .map(|vad| vad.stopped_by(cancel.clone()))
        .map_err(|error| error.message);
    let wav = wav.to_path_buf();
    let (stopped, quiet) = (cancel.clone(), unused.clone());
    let check = move || {
        #[cfg(test)]
        let answer = match &hold {
            // Held until released, or stopped like the real tool.
            Some(hold) => loop {
                if hold.release.recv_timeout(Duration::from_millis(5)).is_ok() {
                    break answer;
                }
                if stopped.load(Ordering::SeqCst) {
                    break Some(Err(crate::voice::STOPPED.to_string()));
                }
            },
            None => answer,
        };
        let detector = answer.unwrap_or_else(|| vad.and_then(|vad| vad.speech(&wav)));
        // Nobody waits for the answer any more, or the recording was already
        // moved on: a detector that could not run is routine then.
        let routine =
            || quiet.load(Ordering::SeqCst) || stopped.load(Ordering::SeqCst) || !wav.exists();
        let detector = match detector {
            Ok(speech) => Some(!speech.is_zero()),
            Err(error) if routine() => {
                log::debug!(
                    "The voice detector stopped after its answer was no longer needed: {error}"
                );
                None
            }
            Err(error) => {
                log::warn!("The voice detector could not run; deciding without it: {error}");
                None
            }
        };
        let verdict = Verdict::from_signals(detector, gate);
        let level = if quiet.load(Ordering::SeqCst) {
            log::Level::Debug
        } else {
            log::Level::Info
        };
        log::log!(
            level,
            "Speech check: detector {detector:?}, loudness gate {gate}: {verdict:?} (in {:?}){}",
            started.elapsed(),
            if level == log::Level::Debug {
                ", after the text went out; not used"
            } else {
                ""
            }
        );
        #[cfg(test)]
        if let Some(hold) = &hold {
            let _ = hold.answered.send(verdict);
        }
        verdict
    };
    if !gate {
        return PendingVerdict::Known(check());
    }
    match thread::Builder::new()
        .name("scribe-speech-check".to_string())
        .spawn(check)
    {
        Ok(handle) => PendingVerdict::Running(RunningCheck {
            handle,
            cancel,
            unused,
            late: core.dictation_worker().late_checks().clone(),
        }),
        Err(error) => {
            log::warn!("Could not start the speech check: {error}; deciding without the detector");
            PendingVerdict::Known(Verdict::from_signals(None, true))
        }
    }
}

/// Tests: the voice detector's answer, in place of the bundled tool.
#[cfg(test)]
pub(crate) fn test_voice_detector(core: &Core) -> Option<Result<std::time::Duration, String>> {
    core.backend()
        .test_voice_detector
        .lock()
        .ok()
        .and_then(|answer| answer.clone())
}

#[cfg(not(test))]
pub(crate) fn test_voice_detector(_core: &Core) -> Option<Result<std::time::Duration, String>> {
    None
}

/// Tests: where a dictation stops dead, as a kill would stop it
/// (`BackendState::test_kill_at`): a panic, which leaves its files as they
/// are.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KillAt {
    /// After the paste, before the transcript is saved.
    BeforeSave,
    /// Right after the save, before the recording is moved into its clip.
    AfterSave,
    /// After the save, before the recording's marker is cleared.
    BeforeClear,
    /// Moving the recording into its clip across volumes, with half of it
    /// copied.
    MidClipCopy,
}

#[cfg(test)]
fn killed_at(state: &BackendState, at: KillAt) {
    if *state.test_kill_at.lock().unwrap() == Some(at) {
        panic!("killed {at:?} (test)");
    }
}

/// Tests: a voice check that waits for `release` before it answers, then
/// sends its verdict on `answered` (`BackendState::test_voice_detector_hold`).
#[cfg(test)]
pub(crate) struct DetectorHold {
    pub(crate) release: std::sync::mpsc::Receiver<()>,
    pub(crate) answered: std::sync::mpsc::Sender<Verdict>,
}

/// Keeps a recording that ended "Nothing heard" for "Transcribe anyway",
/// replacing the one kept before: saved with the app's data when History and
/// "Save audio clips" are on, for this run only otherwise
/// ([`crate::nothing_heard::keep_following`]). Returns whether it is kept.
///
/// "Transcribe anyway" (`forced`) that heard nothing again works on a copy
/// of the kept recording, which is still kept: the copy goes and the
/// original stays, so nothing is re-kept, forgotten or quarantined.
///
/// When a new recording could not be kept, the audio is quarantined in
/// `failed/` like a failed transcription; when that fails too, it is left
/// where it is (`cleanup` spares it): a "no voice" verdict never deletes a
/// recording, and only the stale-temp sweep may take it a day later.
fn keep_nothing_heard(
    core: &Core,
    recording: &RecordingResult,
    wav: &Path,
    cleanup: &WavCleanup,
) -> bool {
    let dirs = core.backend().dirs();
    if recording.forced {
        cleanup.remove();
        return crate::nothing_heard::last(dirs).is_some();
    }
    let kept = keep_with_settings(
        core.backend(),
        wav,
        &crate::nothing_heard::KeptRecording {
            recorded_at: recording.started_at,
            duration_ms: recording.duration_ms,
            is_note: recording.is_note,
            times: recording.times,
        },
    );
    if kept {
        // Kept by a copy whose source could not be removed at once: retry,
        // as for any finished recording.
        cleanup.remove();
    } else if !quarantine_failed_recording(
        &dirs.data_dir,
        wav,
        &recording.session_id,
        "the \"Nothing heard\" recording could not be kept",
    ) {
        log::warn!(
            "Session {}: the \"Nothing heard\" recording could not be kept or quarantined; leaving it in the temp folder",
            recording.session_id
        );
        cleanup.spare();
    }
    kept
}

/// Keeps `wav` as the "Nothing heard" recording where the stored settings
/// allow. The settings are read with the database lock held only for the
/// read, never together with the "Nothing heard" lock (see
/// `nothing_heard::LOCK`).
pub(crate) fn keep_with_settings(
    state: &BackendState,
    wav: &Path,
    about: &crate::nothing_heard::KeptRecording,
) -> bool {
    crate::nothing_heard::keep_following(
        state.dirs(),
        || state.db().and_then(|db| db.get_settings()).ok(),
        wav,
        about,
    )
}

/// Whether a dictation may save its audio as a clip (with "Save audio clips"
/// on): always, except "Transcribe anyway" of a recording kept for this run
/// only, which must not outlive the run as a clip.
fn clip_allowed(recording: &RecordingResult, dirs: &crate::data_hygiene::DataDirs) -> bool {
    !recording.forced
        || crate::nothing_heard::kept_where(dirs) == Some(crate::nothing_heard::Keeping::Saved)
}

/// Transcribes the kept "Nothing heard" recording anyway (not pasted). The
/// text goes where a dictation's text goes: to History when History is on,
/// otherwise only to the Last Transcript Buffer (Paste last, Copy last), and
/// a note to Notes. Errors with `nothing_heard_missing` when there is none.
/// Runs on the dictation worker. The kept recording is forgotten only once
/// the text is saved: when the save fails it stays kept, as it was (for
/// this run only, or with the app's data), for another try.
pub fn transcribe_nothing_heard(core: &Core) -> Result<Option<DictationResult>, CommandError> {
    // A copy, never taken for an orphan at the next start, whatever its
    // file times (`fs::copy` keeps the original's on Windows).
    transcribe_nothing_heard_as(
        core,
        format!("{}{}", recording_file::COPY_PREFIX, uuid::Uuid::new_v4()),
    )
}

/// [`transcribe_nothing_heard`] with the copy's session id (tests give
/// the speech model's text for it).
pub(crate) fn transcribe_nothing_heard_as(
    core: &Core,
    session_id: String,
) -> Result<Option<DictationResult>, CommandError> {
    let dirs = core.backend().dirs().clone();
    // Transcribe a copy, so a failure keeps the original. It is made under
    // the "Nothing heard" lock, so a recording being replaced or removed at
    // that moment is never copied halfway.
    let temp_dir = dirs.temp_recordings();
    fs::create_dir_all(&temp_dir).map_err(|error| {
        CommandError::new(
            "recording_failed",
            format!("Could not prepare the recording. {error}"),
        )
    })?;
    let wav = temp_dir.join(format!("{session_id}.wav"));
    let kept = crate::nothing_heard::copy_last(&dirs, &wav)
        .map_err(|error| {
            let _ = fs::remove_file(&wav);
            CommandError::new(
                "recording_failed",
                format!("Could not read the kept recording. {error}"),
            )
        })?
        .ok_or_else(|| {
            CommandError::new(
                "nothing_heard_missing",
                "There is no recording to transcribe: the last one was already transcribed or replaced.",
            )
        })?;
    // Dated now, not with the original's time `fs::copy` keeps on Windows:
    // the start-up sweep of day-old temp files must not take it from under
    // its transcription.
    if let Ok(file) = fs::File::options().write(true).open(&wav) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
    let settings = core.backend().db()?.get_settings()?;
    crate::session_model::global().pin(&session_id, settings.selected_model_id.as_deref());
    let recording = RecordingResult {
        session_id,
        status: RecordingResultStatus::Completed,
        wav_path: Some(wav.to_string_lossy().into_owned()),
        duration_ms: kept.duration_ms,
        sample_rate: crate::audio::TARGET_SAMPLE_RATE,
        channels: 1,
        bits_per_sample: 16,
        bytes_written: None,
        reason: None,
        started_at: kept.recorded_at,
        stopped_at: Utc::now(),
        times: kept.times,
        is_note: kept.is_note,
        is_transform: false,
        disconnected: false,
        digital_silence: false,
        start_cue_played: true,
        forced: true,
    };
    let result = transcribe_recording(core, recording)?;
    if result
        .as_ref()
        .is_some_and(|result| matches!(result.status, DictationStatus::Saved))
    {
        crate::nothing_heard::forget(&dirs);
    }
    Ok(result)
}

/// A dictation that was digital silence from start to stop: back to Idle
/// like an empty transcript, and the user is told to check the mute switch
/// (error cue, notification, `scribe:microphone-off`) in place of "Nothing
/// heard".
fn finish_silent_recording(parts: Parts) {
    transition_after_empty(parts);
    crate::mic_check::announce(parts, crate::mic_check::MicOff::Silent);
}

/// Self-heals the Error state: after ERROR_RECOVERY_DELAY the app returns to
/// Idle via the normal ResetError transition and "scribe:app-state"
/// event. `entered_at` is the timestamp of the Error snapshot being healed;
/// when any newer state (even a newer Error) has replaced it, the timer
/// expires without doing anything, so it can never clobber later activity.
fn schedule_error_recovery(parts: OwnedParts, entered_at: DateTime<Utc>) {
    thread::spawn(move || {
        thread::sleep(ERROR_RECOVERY_DELAY);

        let state = &parts.backend;
        // Check-and-transition under a single lock so the recovery can never
        // race a state change that happens between the check and the reset.
        let snapshot = {
            let Ok(mut machine) = state.app_state() else {
                return;
            };
            if machine.status() != &AppStatus::Error || machine.snapshot().updated_at != entered_at
            {
                return;
            }
            let Ok(snapshot) = machine.transition(AppEvent::ResetError) else {
                return;
            };
            snapshot
        };

        log::info!(
            "Error state self-healed to Idle after {:?}",
            ERROR_RECOVERY_DELAY
        );
        parts.parts().publish(&snapshot);
        parts.host.update_tray_status(snapshot.status.clone());
    });
}

/// Where the clip of transcript `transcript_id` lives: `clips/{id}.wav` in
/// the app data folder, the permanent home of saved dictation clips.
fn clip_path(dirs: &crate::data_hygiene::DataDirs, transcript_id: &str) -> PathBuf {
    dirs.clips().join(format!("{transcript_id}.wav"))
}

/// After the save: moves the recording at `source` into the clip the saved
/// `transcript` points at. Until this move the recording is in the temp
/// folder with its marker, kept in `failed/` at the next start if Scribe
/// stops; after it, the clip has the saved row that keeps it from the
/// orphaned-clip sweep. When the move fails, the reference goes (from the
/// row, the Last Transcript Buffer and `transcript`) and the recording is
/// left to the caller's cleanup, as before: a clip failure never fails the
/// dictation.
fn keep_clip(state: &BackendState, source: &Path, transcript: &mut Transcript) {
    let Some(target) = transcript.audio_path.clone() else {
        return;
    };
    #[cfg(test)]
    killed_at(state, KillAt::AfterSave);
    #[cfg(test)]
    if *state.test_kill_at.lock().unwrap() == Some(KillAt::MidClipCopy) {
        // Another volume, and the kill comes with half the clip copied.
        let _ = move_into_clip_by(
            source,
            Path::new(&target),
            |_, _| Err(std::io::Error::other("another volume (test)")),
            |from, to| {
                let bytes = fs::read(from)?;
                fs::write(to, &bytes[..bytes.len() / 2])?;
                panic!("killed {:?} (test)", KillAt::MidClipCopy);
            },
        );
    }
    // A copy that fails leaves nothing under the clip's name
    // (`move_into_clip_by`), so only the reference has to go.
    let Err(error) = move_into_clip(source, Path::new(&target)) else {
        return;
    };
    log::warn!(
        "Could not save audio clip for transcript {}: {}",
        transcript.id,
        error.message
    );
    if let Err(error) = state.db().and_then(|db| db.forget_clip(&target)) {
        log::warn!(
            "Transcript {} still points at an audio clip that was not saved ({}): {}",
            transcript.id,
            error.code,
            error.message
        );
    }
    transcript.audio_path = None;
}

/// Start-up repair, after recordings interrupted by a crash or a kill were
/// kept in `failed/`: a kill between a transcript's save and its clip's
/// move ([`keep_clip`]) leaves the row (and the Last Transcript Buffer)
/// pointing at a clip that is not there, with the audio among those kept.
/// Their references go, so the app no longer offers audio that is not
/// there; no file is deleted.
///
/// Run only at a start that kept such a recording (`data_hygiene`): that
/// kill always leaves its marked recording for a later start to keep, so
/// the repair runs at the start that keeps it, and a normal start never
/// looks at History. When it runs, it looks at the clip references of every
/// transcript made before this run started, since the row can be of any age
/// (the start that keeps the recording may come long after the kill): one
/// file check per clip in History. Transcripts of this run, or of another
/// Scribe sharing the folder whose clip may be moving right now, are left
/// alone.
///
/// The files are checked without the database: the app is usable while
/// this runs, and a slow or synced disk must not hold up a dictation that
/// reads its settings. The database is taken once to list the references,
/// then once per missing clip to forget it. When `clips/` itself is not
/// there or can't be read (a data drive unplugged or unreachable), nothing
/// is checked: every clip would look missing.
pub(crate) fn forget_clips_never_moved(state: &BackendState) {
    forget_clips_never_moved_by(state, |clip| clip.try_exists());
}

/// [`forget_clips_never_moved`] with each clip's existence told by
/// `exists` (tests watch the database lock from it). A clip is forgotten
/// only when `exists` says it is not there, never on an error.
fn forget_clips_never_moved_by(
    state: &BackendState,
    mut exists: impl FnMut(&Path) -> std::io::Result<bool>,
) {
    let clips = state.dirs().clips();
    if let Err(error) = fs::read_dir(&clips) {
        if error.kind() != std::io::ErrorKind::NotFound {
            log::warn!(
                "Not checking for audio clips that were never saved: the clips folder can't be read ({})",
                error.kind()
            );
        }
        return;
    }
    let started = DateTime::<Utc>::from(state.started());
    // The guard goes at the end of this statement.
    let candidates = match state
        .db()
        .and_then(|db| db.clip_references_before(&clips, started))
    {
        Ok(candidates) => candidates,
        Err(error) => {
            log::warn!(
                "Could not check for audio clips that were never saved ({}): {}",
                error.code,
                error.message
            );
            return;
        }
    };
    let mut forgotten = 0;
    for clip in candidates {
        if !matches!(exists(Path::new(&clip)), Ok(false)) {
            continue;
        }
        // `forget_clip` clears only what still names this clip.
        match state.db().and_then(|db| db.forget_clip(&clip)) {
            Ok(()) => forgotten += 1,
            Err(error) => {
                log::warn!(
                    "Could not remove a reference to an audio clip that was never saved ({}): {}",
                    error.code,
                    error.message
                );
                return;
            }
        }
    }
    if forgotten > 0 {
        log::warn!(
            "{forgotten} saved dictation(s) pointed at an audio clip that was never saved; the reference was removed (the audio is with the failed recordings)"
        );
    }
}

/// Moves the finished recording WAV to `target` in the clips folder.
/// fs::rename cannot cross volumes (the recording temp dir may live on a
/// different one than app data), so it falls back to copy + delete.
fn move_into_clip(wav_path: &Path, target: &Path) -> Result<(), CommandError> {
    move_into_clip_by(
        wav_path,
        target,
        |from, to| fs::rename(from, to),
        |from, to| fs::copy(from, to),
    )
}

/// The name a clip is copied under before it is renamed to `target`:
/// `<id>.copying.wav` beside it. It ends in `.wav` and no row points at
/// it, so a copy that a crash broke off is taken by the orphaned-clip
/// sweep once its grace has passed.
fn clip_copy_name(target: &Path) -> PathBuf {
    let stem = target
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    target.with_file_name(format!("{stem}.copying.wav"))
}

/// [`move_into_clip`] with the move done by `rename` and, when that fails
/// (another volume), the fallback's copy by `copy` (tests make them fail).
/// The copy goes to [`clip_copy_name`] and is renamed into place only once
/// whole: a copy that fails or a crash halfway through never leaves a
/// truncated file under the clip's own name.
fn move_into_clip_by(
    wav_path: &Path,
    target: &Path,
    rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
    copy: impl FnOnce(&Path, &Path) -> std::io::Result<u64>,
) -> Result<(), CommandError> {
    let failed = |error: std::io::Error| {
        CommandError::new(
            "audio_clip_save_failed",
            format!("Could not save audio clip {}. {}", target.display(), error),
        )
    };
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir).map_err(|error| {
            CommandError::new(
                "audio_clip_save_failed",
                format!("Could not create clips folder {}. {}", dir.display(), error),
            )
        })?;
    }
    if rename(wav_path, target).is_ok() {
        return Ok(());
    }
    let copying = clip_copy_name(target);
    if let Err(error) = copy(wav_path, &copying).and_then(|_| fs::rename(&copying, target)) {
        let _ = fs::remove_file(&copying);
        return Err(failed(error));
    }
    // The source delete may fail (e.g. a lingering handle); WavCleanup
    // retries it right after.
    let _ = fs::remove_file(wav_path);
    Ok(())
}

/// Deletes the temp recording WAV once transcription is done. When the
/// success path saved the WAV as a clip, the move already consumed the
/// source and this remove is a harmless no-op.
struct WavCleanup {
    path: PathBuf,
    /// Set when the WAV must stay where it is: a recording that could be
    /// neither kept nor quarantined.
    spared: std::cell::Cell<bool>,
    /// A speech check the text went out without, still reading the WAV.
    late: std::cell::RefCell<Option<LateCheck>>,
}

impl WavCleanup {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            spared: std::cell::Cell::new(false),
            late: Default::default(),
        }
    }

    /// From now on `remove` leaves the WAV alone, and its marker
    /// (`recording_file::pending_marker`) stays: it is the only copy, for
    /// the next start to keep.
    fn spare(&self) {
        self.spared.set(true);
    }

    /// The recording's session: its file is `<session>.wav`.
    fn session(&self) -> Option<&str> {
        self.path.file_stem().and_then(|stem| stem.to_str())
    }

    /// The dictation's result has reached the person (pasted and saved,
    /// kept as "Nothing heard", or decided as silence): removes the WAV and
    /// its marker. A WAV that could not be removed (a voice check still
    /// reading it) stays unmarked, a leftover for the sweep, never kept
    /// again at the next start.
    fn remove(&self) {
        if self.spared.get() {
            return;
        }
        let _ = fs::remove_file(&self.path);
        if let Some(session) = self.session() {
            recording_file::clear_pending(&self.path, session);
        }
    }

    /// `check` may still have the WAV open when the dictation is done with
    /// it, so a move or delete can fail meanwhile (Windows): it is reaped
    /// when this cleanup ends.
    fn after_late_check(&self, check: LateCheck) {
        *self.late.borrow_mut() = Some(check);
    }
}

impl Drop for WavCleanup {
    /// The dictation is done with the recording: a speech check it went out
    /// without is left to finish, then removes the WAV the dictation could
    /// not, unless it is spared. A dictation that panicked never decided
    /// what happens to its recording, so the WAV is kept then.
    fn drop(&mut self) {
        if let Some(check) = self.late.get_mut().take() {
            check.reap(
                self.path.clone(),
                !self.spared.get() && !std::thread::panicking(),
            );
        }
    }
}

/// A speech check nobody waits for any more, with its dictation.
struct LateCheck {
    check: RunningCheck,
    session_id: String,
}

impl LateCheck {
    /// Waits for the check, on a reaper thread kept in the dictation
    /// worker's [`crate::voice::LateChecks`] (or here, when it has already
    /// ended), then removes `wav` when `remove` and it is still there: the
    /// dictation's own move or delete failed while the detector held it
    /// open. Bounded by the detector's time limit; `LateChecks::stop_all`
    /// stops the detector and waits for the reaper (update, shutdown).
    fn reap(self, wav: PathBuf, remove: bool) {
        let LateCheck {
            check:
                RunningCheck {
                    handle,
                    cancel,
                    late,
                    ..
                },
            session_id,
        } = self;
        let ended = handle.is_finished();
        let finish = move || {
            let _ = handle.join();
            if remove && wav.exists() {
                match fs::remove_file(&wav) {
                    Ok(()) => log::info!(
                        "Session {session_id}: removed the recording's temp copy once the voice detector let it go"
                    ),
                    Err(error) => log::warn!(
                        "Session {session_id}: could not remove the recording's temp copy ({error}); the startup sweep will"
                    ),
                }
            }
        };
        if ended {
            finish();
            return;
        }
        match thread::Builder::new()
            .name("scribe-speech-check-reaper".to_string())
            .spawn(finish)
        {
            Ok(reaper) => late.add(cancel, reaper),
            Err(error) => {
                // The check still ends within its time limit; only the temp
                // copy may wait for the startup sweep.
                cancel.store(true, Ordering::SeqCst);
                log::warn!("Could not wait for the speech check: {error}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::prune_failed_recordings;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("scribe-test-{}-{}", tag, uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn wav_count(dir: &Path) -> usize {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|entry| entry.path().extension().and_then(|e| e.to_str()) == Some("wav"))
            .count()
    }

    #[test]
    fn prune_failed_recordings_caps_the_folder_and_spares_non_wavs() {
        let dir = unique_temp_dir("prune");
        for index in 0..25 {
            fs::write(dir.join(format!("rec-{:02}.wav", index)), b"RIFF").unwrap();
        }
        // A non-WAV alongside the clips must never be counted or deleted.
        fs::write(dir.join("notes.txt"), b"keep me").unwrap();

        prune_failed_recordings(&dir, 20);

        assert_eq!(wav_count(&dir), 20, "should keep exactly `keep` WAVs");
        assert!(
            dir.join("notes.txt").exists(),
            "non-WAV files must be left untouched"
        );

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn prune_failed_recordings_is_a_noop_under_the_cap() {
        let dir = unique_temp_dir("prune-under");
        for index in 0..5 {
            fs::write(dir.join(format!("rec-{}.wav", index)), b"RIFF").unwrap();
        }

        prune_failed_recordings(&dir, 20);

        assert_eq!(wav_count(&dir), 5);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn prune_failed_recordings_tolerates_a_missing_folder() {
        // Best-effort: a directory that does not exist must not panic.
        prune_failed_recordings(Path::new("/scribe-nonexistent/failed/xyz"), 20);
    }

    /// A finished recording, a start an hour later: what that start keeps.
    fn kept_at_a_later_start(temp: &Path, data: &Path) -> usize {
        crate::recording_file::keep_interrupted_recordings(
            temp,
            data,
            None,
            std::time::SystemTime::now() + std::time::Duration::from_secs(60 * 60),
        )
    }

    /// A marked recording `<name>.wav` in `temp`.
    fn marked(temp: &Path, name: &str) -> PathBuf {
        let wav = temp.join(format!("{name}.wav"));
        fs::write(&wav, b"RIFF....WAVE").unwrap();
        fs::write(crate::recording_file::pending_marker(temp, name), b"").unwrap();
        wav
    }

    /// The marker follows what became of the result: removed with the WAV
    /// once the result reached the person, even when the WAV itself could
    /// not be removed (a leftover for the sweep, never kept again); kept
    /// with a WAV left in place unkept (spared), so the next start keeps
    /// it; moved away with a WAV quarantined after a failure.
    #[test]
    fn the_marker_follows_the_result() {
        let dir = unique_temp_dir("pending");
        let (temp, data) = (dir.join("temp"), dir.join("data"));
        fs::create_dir_all(&temp).unwrap();

        let delivered = marked(&temp, "delivered");
        super::WavCleanup::new(delivered).remove();
        assert_eq!(fs::read_dir(&temp).unwrap().count(), 0);

        // Delivered, but the WAV stays (held by another program): only the
        // marker goes.
        let held = marked(&temp, "held");
        let cleanup = super::WavCleanup::new(held.clone());
        fs::remove_file(&held).unwrap();
        fs::create_dir(&held).unwrap();
        cleanup.remove();
        assert!(held.exists());
        assert!(!temp.join("held.pending").exists());
        fs::remove_dir(&held).unwrap();

        let spared = marked(&temp, "spared");
        let cleanup = super::WavCleanup::new(spared.clone());
        cleanup.spare();
        cleanup.remove();
        assert!(spared.exists() && temp.join("spared.pending").exists());
        assert_eq!(kept_at_a_later_start(&temp, &data), 1);

        let failed = marked(&temp, "failed");
        assert!(super::quarantine_failed_recording(
            &data, &failed, "failed", "a test"
        ));
        assert_eq!(fs::read_dir(&temp).unwrap().count(), 0);
        let _ = fs::remove_dir_all(&dir);
    }
}

/// The dictation paths on the engine's parts: the events each one sends, in
/// order, with no model, clipboard or window.
#[cfg(test)]
mod engine_tests {
    use super::*;
    use crate::dictation_state::test_parts::Fixture;
    use serde_json::json;
    use std::cell::Cell;

    const TO_TRANSCRIBING: [AppEvent; 3] = [
        AppEvent::StartRecording,
        AppEvent::StopRecording,
        AppEvent::ValidAudio,
    ];

    fn recording(is_note: bool) -> RecordingResult {
        RecordingResult {
            session_id: "session-1".to_string(),
            status: RecordingResultStatus::Completed,
            wav_path: Some("/tmp/session-1.wav".to_string()),
            duration_ms: 1_200,
            sample_rate: 16_000,
            channels: 1,
            bits_per_sample: 16,
            bytes_written: None,
            reason: None,
            started_at: Utc::now(),
            stopped_at: Utc::now(),
            times: None,
            is_note,
            is_transform: false,
            disconnected: false,
            digital_silence: false,
            forced: false,
            start_cue_played: true,
        }
    }

    fn transcript(text: &str, is_note: bool) -> Transcript {
        let mut transcript = Transcript::new_last_buffer(
            text,
            Some(1_200),
            Some("base.en".to_string()),
            Some("en".to_string()),
        )
        .unwrap();
        transcript.is_note = is_note;
        transcript
    }

    #[test]
    fn an_empty_dictation_sends_its_message() {
        let fixture = Fixture::new();
        crate::sounds::tests::take_played();
        emit_dictation_empty(fixture.parts());
        assert_eq!(
            fixture.sent(),
            [(
                "scribe:dictation-empty",
                json!({"message": EMPTY_DICTATION_MESSAGE})
            )]
        );
        assert!(
            crate::sounds::tests::take_played().is_empty(),
            "a quick tap that was too short does not buzz"
        );
    }

    #[test]
    fn a_dictation_that_heard_nothing_plays_only_the_stop_cue() {
        let fixture = Fixture::new();
        crate::sounds::tests::take_played();
        // Every recording end plays the stop cue first.
        crate::sounds::play(&fixture.backend, crate::sounds::Cue::Stop);
        nothing_heard(fixture.parts(), false);
        assert_eq!(
            fixture.sent(),
            [(
                "scribe:dictation-empty",
                json!({"message": EMPTY_DICTATION_MESSAGE})
            )]
        );
        assert_eq!(
            crate::sounds::tests::take_played(),
            [crate::sounds::Cue::Stop],
            "a working microphone that heard no speech must not sound like a fault"
        );
    }

    #[test]
    fn an_all_silent_dictation_says_check_the_mute_switch_instead_of_nothing_heard() {
        let fixture = Fixture::new();
        fixture.drive(&TO_TRANSCRIBING);
        crate::sounds::tests::take_played();
        finish_silent_recording(fixture.parts());
        assert_eq!(fixture.status(), AppStatus::Idle);
        let sent = fixture.sent();
        assert!(sent
            .iter()
            .all(|(name, _)| *name != "scribe:dictation-empty"));
        assert!(sent.contains(&(
            "scribe:microphone-off",
            json!({
                "reason": "silent",
                "message": crate::mic_check::MicOff::Silent.message()
            })
        )));
        assert_eq!(
            crate::sounds::tests::take_played(),
            [crate::sounds::Cue::Error]
        );
    }

    /// The output functions announce their own failures, so the dictation
    /// must not announce a failed output a second time (two identical toasts).
    #[test]
    fn a_failed_output_is_not_announced_again_by_the_dictation() {
        let fixture = Fixture::new();
        settle_output(
            &transcript("hello there", false),
            Err(CommandError::new("paste_failed", "could not paste")),
        );
        assert_eq!(fixture.sent(), []);
    }

    #[test]
    fn transitions_leave_transcribing_once_and_otherwise_send_nothing() {
        let fixture = Fixture::new();
        fixture.drive(&TO_TRANSCRIBING);

        transition_after_empty(fixture.parts());
        assert_eq!(fixture.published_states(), ["Idle"]);

        // Already past Transcribing: no transition and nothing sent.
        transition_after_success(fixture.parts());
        transition_after_failure(fixture.parts());
        assert_eq!(fixture.published_states(), ["Idle"]);
        assert_eq!(fixture.status(), AppStatus::Idle);
    }

    #[test]
    fn a_transform_with_no_captured_selection_returns_to_idle_then_says_so() {
        let fixture = Fixture::new();
        fixture.drive(&TO_TRANSCRIBING);
        let applied = Cell::new(false);

        let result = finish_selection_transform_in(
            fixture.parts(),
            &AppSettings::default(),
            "make it formal",
            |_, _| {
                applied.set(true);
                Err(CommandError::new("unexpected", "Nothing should be pasted."))
            },
        )
        .unwrap();

        assert!(result.is_none());
        assert!(!applied.get());
        let sent = fixture.sent();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].0, "scribe:app-state");
        assert_eq!(sent[0].1["status"], "Idle");
        assert_eq!(
            sent[1],
            (
                "scribe:selection-transform-failed",
                json!("No selected text was captured. Highlight text, then trigger Transform Selection.")
            )
        );
        // And outside Scribe's window, which is usually closed by then.
        assert_eq!(
            fixture.recorder.calls(),
            [crate::host::HostCall::Notify {
                title: "Scribe couldn't transform the text".to_string(),
                body: "No selected text was captured. Highlight text, then trigger Transform Selection."
                    .to_string(),
            }]
        );
    }

    /// The server repeats the selection in its refusal, as FastAPI servers
    /// do: neither the log, the window nor the notification gets a word of
    /// it, and none gets the password in the address.
    #[test]
    fn a_refused_transform_keeps_the_selection_out_of_the_log_and_the_notification() {
        crate::test_log::start();
        let server = crate::test_http::Server::start("422 Unprocessable Entity", |request| {
            let (_, body) = request.split_once("\r\n\r\n").unwrap();
            let sent: serde_json::Value = serde_json::from_str(body).unwrap();
            json!({ "detail": [{ "input": sent["messages"][1]["content"] }] }).to_string()
        });
        let fixture = Fixture::new();
        fixture.drive(&TO_TRANSCRIBING);
        fixture
            .backend
            .set_pending_transform(CapturedSelection::of("zebra-selection"));
        let settings = AppSettings {
            notes_analysis_enabled: true,
            notes_analysis_endpoint: format!("http://dana:zebra-password@{}/v1", server.addr),
            notes_analysis_model: "m".into(),
            ..AppSettings::default()
        };

        finish_selection_transform_in(fixture.parts(), &settings, "zebra-instruction", |_, _| {
            unreachable!("the server refused")
        })
        .unwrap();

        assert!(server.seen()[0].contains("zebra-selection"));
        assert!(server.seen()[0].contains("zebra-instruction"));
        let shown = format!("{:?} {:?}", fixture.sent(), fixture.recorder.calls());
        assert!(shown.contains("422"), "{shown}");
        assert!(!shown.contains("zebra"), "{shown}");
        assert_eq!(crate::test_log::lines_with("zebra"), Vec::<String>::new());
        // Logged by its code alone, whatever the message says.
        let logged = crate::test_log::lines_with("Selection transform failed");
        assert!(!logged.is_empty());
        for line in logged {
            assert!(
                line.ends_with("Selection transform failed (note_analysis_failed)"),
                "{line}"
            );
        }
    }

    #[test]
    fn a_saved_dictation_is_announced_and_wakes_the_backup_when_it_is_on() {
        let fixture = Fixture::new();
        let settings = AppSettings {
            github_sync_all_transcripts: true,
            ..AppSettings::default()
        };
        let woken = Cell::new(0);

        let result = save_and_announce(
            &fixture.backend,
            fixture.host.as_ref(),
            || woken.set(woken.get() + 1),
            &settings,
            &recording(false),
            transcript("hello there", false),
            None,
            None,
            "base.en".to_string(),
            321,
        );

        assert!(matches!(result.status, DictationStatus::Saved));
        assert_eq!(result.transcription_latency_ms, 321);
        assert_eq!(result.duration_ms, 1_200);
        assert_eq!(woken.get(), 1);
        assert_eq!(
            fixture.sent(),
            [(
                "scribe:dictation-transcribed",
                serde_json::to_value(&result).unwrap()
            )]
        );
        let last = fixture.backend.last_transcript().unwrap().unwrap();
        assert_eq!(last.text, "hello there");

        // A note, with the notes backup off: saved and announced, the backup
        // left asleep.
        let result = save_and_announce(
            &fixture.backend,
            fixture.host.as_ref(),
            || woken.set(woken.get() + 1),
            &settings,
            &recording(true),
            transcript("a note", true),
            None,
            None,
            "base.en".to_string(),
            5,
        );
        assert!(matches!(result.status, DictationStatus::Saved));
        assert_eq!(woken.get(), 1);
        assert_eq!(fixture.sent().len(), 2);
        assert_eq!(fixture.sent()[1].0, "scribe:dictation-transcribed");
    }

    /// "Transcribe anyway" with History off: the text is saved as any
    /// dictation's is with History off, to the Last Transcript Buffer only
    /// (Paste last, Copy last), never to History against the setting.
    #[test]
    fn transcribed_anyway_with_history_off_goes_only_to_the_last_transcript() {
        let fixture = Fixture::new();
        let settings = AppSettings {
            history_enabled: false,
            ..AppSettings::default()
        };
        let mut forced = recording(false);
        forced.forced = true;

        let result = save_and_announce(
            &fixture.backend,
            fixture.host.as_ref(),
            || {},
            &settings,
            &forced,
            transcript("a quiet word", false),
            None,
            None,
            "base.en".to_string(),
            5,
        );

        assert!(matches!(result.status, DictationStatus::Saved));
        let db = fixture.backend.db().unwrap();
        assert!(db.list_recent_transcripts(10).unwrap().is_empty());
        assert_eq!(
            db.get_last_transcript().unwrap().unwrap().text,
            "a quiet word"
        );
    }

    #[test]
    fn a_dictation_that_could_not_be_saved_says_so_and_stays_for_paste_last() {
        let fixture = Fixture::new();
        // A poisoned database lock makes every save fail.
        let backend = fixture.backend.clone();
        let _ = std::thread::spawn(move || {
            let _db = backend.db().unwrap();
            panic!("poison the database lock for this test");
        })
        .join();
        assert!(fixture.backend.db().is_err());

        let settings = AppSettings {
            github_sync_all_transcripts: true,
            ..AppSettings::default()
        };
        let recording_wav = fixture.root.join("recording.wav");
        fs::create_dir_all(&fixture.root).unwrap();
        fs::write(&recording_wav, b"RIFF").unwrap();
        let clip = fixture.root.join("clips").join("clip.wav");
        let mut unsaved = transcript("hello there", false);
        unsaved.audio_path = Some(clip.to_string_lossy().into_owned());
        let id = unsaved.id.clone();
        let woken = Cell::new(0);

        let result = save_and_announce(
            &fixture.backend,
            fixture.host.as_ref(),
            || woken.set(woken.get() + 1),
            &settings,
            &recording(false),
            unsaved,
            Some(&recording_wav),
            None,
            "base.en".to_string(),
            321,
        );

        assert!(matches!(result.status, DictationStatus::NotSaved));
        assert_eq!(result.transcript.audio_path, None);
        // A transcript that was never saved gets no clip: the recording
        // stays where it was, for the caller's cleanup.
        assert!(!clip.exists());
        assert!(recording_wav.is_file());
        // No backup wake and no dictation-transcribed: only the save failure.
        assert_eq!(woken.get(), 0);
        assert_eq!(
            fixture.sent(),
            [(
                "scribe:dictation-save-failed",
                json!({
                    "transcriptId": id,
                    "message": "Scribe couldn't save this dictation to History. Paste last still has it until you close Scribe.",
                })
            )]
        );
        // Paste last still has it.
        let last = fixture.backend.last_transcript().unwrap().unwrap();
        assert_eq!(last.id, id);
        assert_eq!(last.text, "hello there");
        // Pasted (no undelivered recording given): nothing is kept.
        assert!(!fixture.backend.dirs().failed_recordings().exists());
    }

    /// A save that fails for a text that never reached the person's app (a
    /// note here): its recording is moved into the failed recordings, byte
    /// for byte, and the notice says so.
    #[test]
    fn an_unsaved_text_that_was_not_pasted_keeps_its_recording() {
        let fixture = Fixture::new();
        let backend = fixture.backend.clone();
        let _ = std::thread::spawn(move || {
            let _db = backend.db().unwrap();
            panic!("poison the database lock for this test");
        })
        .join();
        assert!(fixture.backend.db().is_err());

        let recording_wav = fixture.root.join("recordings").join("session-note.wav");
        fs::create_dir_all(recording_wav.parent().unwrap()).unwrap();
        fs::write(&recording_wav, b"RIFF note audio").unwrap();
        let note = transcript("buy milk", true);
        let id = note.id.clone();
        let mut recording = recording(true);
        recording.session_id = "session-note".to_string();

        let result = save_and_announce(
            &fixture.backend,
            fixture.host.as_ref(),
            || {},
            &AppSettings::default(),
            &recording,
            note,
            None,
            Some(&recording_wav),
            "base.en".to_string(),
            5,
        );

        assert!(matches!(result.status, DictationStatus::NotSaved));
        assert!(!recording_wav.exists(), "moved, not copied");
        let kept = fixture
            .backend
            .dirs()
            .failed_recordings()
            .join("session-note.wav");
        assert_eq!(fs::read(kept).unwrap(), b"RIFF note audio");
        assert_eq!(
            fixture.sent(),
            [(
                "scribe:dictation-save-failed",
                json!({
                    "transcriptId": id,
                    "message": "Scribe couldn't save this dictation to History. Copy last still has it until you close Scribe, and its recording is kept in Failed recordings.",
                })
            )]
        );
    }

    /// Only a text that was pasted counts as delivered: copied only, a
    /// skipped paste (left on the clipboard), a failed output and no output
    /// (Save only) do not.
    #[test]
    fn only_a_paste_counts_as_delivered() {
        let output = |copied: bool, pasted_: bool, status: crate::output::OutputStatus| {
            Ok(Some(OutputResult {
                transcript_id: "t".to_string(),
                action: crate::output::OutputAction::Paste,
                status,
                output_mode: crate::settings::OutputMode::AutoPaste,
                paste_method: None,
                copied,
                pasted: pasted_,
                clipboard_restored: None,
                clipboard_preservation: crate::output::ClipboardPreservation::Untouched,
                clipboard_restore_error: None,
                message: String::new(),
            }))
        };
        use crate::output::OutputStatus::*;
        assert!(pasted(&output(false, true, Completed)));
        assert!(pasted(&output(true, true, ClipboardRestoreFailed)));
        let mut voice = output(false, true, Completed);
        voice.as_mut().unwrap().as_mut().unwrap().action = crate::output::OutputAction::PasteAudio;
        assert!(!pasted(&voice), "its words are only in Scribe");
        assert!(pasted_as_audio(&voice));
        assert!(!pasted_as_audio(&output(false, true, Completed)));
        assert!(!pasted(&output(true, false, Completed)));
        assert!(!pasted(&output(true, false, PasteSkipped)));
        assert!(!pasted(&Ok(None)));
        assert!(!pasted(&Err(CommandError::new("paste_failed", "no"))));
    }

    /// Across volumes (the rename fails), a copy that fails halfway leaves
    /// nothing under the clip's name and no partial copy, and the recording
    /// stays where it was; a copy that works lands whole under the name,
    /// with nothing else in `clips/`.
    #[test]
    fn a_clip_copied_across_volumes_appears_only_whole() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("recording.wav");
        fs::write(&wav, b"RIFF the whole recording").unwrap();
        let clips = dir.path().join("clips");
        let target = clips.join("clip-id.wav");
        let another_volume = |_: &Path, _: &Path| Err(std::io::Error::other("another volume"));

        let error = move_into_clip_by(&wav, &target, another_volume, |from, to| {
            let bytes = fs::read(from)?;
            fs::write(to, &bytes[..bytes.len() / 2])?;
            Err(std::io::Error::other("the disk filled up"))
        })
        .unwrap_err();
        assert_eq!(error.code, "audio_clip_save_failed");
        assert!(!target.exists(), "nothing under the clip's name");
        assert_eq!(fs::read_dir(&clips).unwrap().count(), 0, "no partial copy");
        assert_eq!(fs::read(&wav).unwrap(), b"RIFF the whole recording");

        move_into_clip_by(&wav, &target, another_volume, |from, to| fs::copy(from, to)).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"RIFF the whole recording");
        assert!(!wav.exists());
        let names: Vec<_> = fs::read_dir(&clips)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(names, ["clip-id.wav"]);
    }

    /// A copy a crash broke off (`<id>.copying.wav`) has no row pointing at
    /// it, so the orphaned-clip sweep takes it once its grace has passed,
    /// and never the clip the row points at.
    #[test]
    fn a_broken_off_clip_copy_is_swept() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = crate::data_hygiene::DataDirs {
            data_dir: dir.path().to_path_buf(),
            cache_dir: dir.path().join("cache"),
        };
        fs::create_dir(dirs.clips()).unwrap();
        let target = dirs.clips().join("clip-id.wav");
        let copying = clip_copy_name(&target);
        assert_eq!(copying, dirs.clips().join("clip-id.copying.wav"));
        fs::write(&target, b"RIFF").unwrap();
        fs::write(&copying, b"RI").unwrap();
        let referenced = [target.to_string_lossy().into_owned()];

        // Inside the grace: kept, as a clip being saved would be.
        let sweep = |older_than| {
            crate::data_hygiene::set_orphan_clips_aside(
                &dirs,
                &referenced,
                None,
                older_than,
                chrono::Local::now().date_naive(),
            )
        };
        sweep(std::time::SystemTime::now() - Duration::from_secs(60 * 60));
        assert!(copying.exists());

        sweep(std::time::SystemTime::now() + Duration::from_secs(60));
        assert!(!copying.exists(), "swept");
        assert!(target.exists(), "the referenced clip stays");
    }

    /// Saved, then the recording could not be moved into its clip: the
    /// dictation is still saved, and nothing points at a clip that is not
    /// there (not the row, not the Last Transcript Buffer, not the result).
    #[test]
    fn a_clip_that_could_not_be_moved_is_forgotten_and_the_text_stays_saved() {
        let fixture = Fixture::new();
        let settings = AppSettings {
            history_enabled: true,
            ..AppSettings::default()
        };
        fs::create_dir_all(&fixture.root).unwrap();
        // Gone before the move: rename and copy both fail.
        let missing = fixture.root.join("gone.wav");
        let clip = fixture.root.join("clips").join("clip.wav");
        let mut saved = transcript("hello there", false);
        saved.audio_path = Some(clip.to_string_lossy().into_owned());
        let id = saved.id.clone();

        let result = save_and_announce(
            &fixture.backend,
            fixture.host.as_ref(),
            || {},
            &settings,
            &recording(false),
            saved,
            Some(&missing),
            None,
            "base.en".to_string(),
            5,
        );

        assert!(matches!(result.status, DictationStatus::Saved));
        assert_eq!(result.transcript.audio_path, None);
        assert!(!clip.exists());
        let db = fixture.backend.db().unwrap();
        let row = db.get_transcript_by_id(&id).unwrap().expect("in History");
        assert_eq!(row.text, "hello there");
        assert_eq!(row.audio_path, None);
        assert!(db.referenced_clip_paths().unwrap().is_empty());
    }
}

/// The kept "Nothing heard" recording on a real engine (no speech model).
#[cfg(test)]
mod kept_recording_tests {
    use super::*;
    use crate::core::test_core::TestCore;
    use crate::nothing_heard::{keep, kept_where, last, Keeping, KeptRecording};

    fn about(days_old: i64) -> KeptRecording {
        KeptRecording {
            recorded_at: Utc::now() - chrono::Duration::days(days_old),
            duration_ms: 900,
            is_note: false,
            times: None,
        }
    }

    fn keep_a_recording(core: &Core, keeping: Keeping, days_old: i64) {
        let dirs = core.backend().dirs();
        fs::create_dir_all(&dirs.data_dir).unwrap();
        let wav = dirs.data_dir.join("incoming.wav");
        fs::write(&wav, b"RIFF-kept").unwrap();
        assert!(keep(dirs, keeping, &wav, &about(days_old)));
    }

    fn change_settings(core: &Core, change: impl FnOnce(&mut AppSettings)) {
        let db = core.backend().db().unwrap();
        let mut settings = db.get_settings().unwrap();
        change(&mut settings);
        db.save_settings(&settings).unwrap();
    }

    fn files_in(dir: &Path) -> usize {
        fs::read_dir(dir)
            .map(|entries| entries.flatten().count())
            .unwrap_or(0)
    }

    fn recording_at(wav: &Path, forced: bool) -> RecordingResult {
        RecordingResult {
            session_id: "session-kept".to_string(),
            status: RecordingResultStatus::Completed,
            wav_path: Some(wav.to_string_lossy().into_owned()),
            duration_ms: 900,
            sample_rate: 16_000,
            channels: 1,
            bits_per_sample: 16,
            bytes_written: None,
            reason: None,
            started_at: Utc::now(),
            stopped_at: Utc::now(),
            times: None,
            is_note: false,
            is_transform: false,
            disconnected: false,
            digital_silence: false,
            forced,
            start_cue_played: true,
        }
    }

    /// History off, and "Transcribe anyway" fails three times (no speech
    /// model): its temp copies are deleted, nothing reaches `failed/` (which
    /// would outlive the run), and the kept recording is still there.
    #[test]
    fn failed_transcribe_anyway_leaves_nothing_in_failed_and_keeps_the_recording() {
        let test = TestCore::new();
        change_settings(&test.core, |settings| settings.history_enabled = false);
        keep_a_recording(&test.core, Keeping::ThisRunOnly, 0);
        let dirs = test.core.backend().dirs().clone();

        for _ in 0..3 {
            assert!(transcribe_nothing_heard(&test.core).is_err());
        }

        assert_eq!(files_in(&dirs.failed_recordings()), 0);
        assert_eq!(files_in(&dirs.temp_recordings()), 0, "the copies are gone");
        let (audio, _) = last(&dirs).expect("still kept");
        assert_eq!(fs::read(audio).unwrap(), b"RIFF-kept");
        test.core.shutdown();
    }

    /// "Transcribe anyway" whose text can't be saved (the database refuses
    /// History rows), for a recording kept with the app's data and one kept
    /// for this run only: the text is in Paste last, its copy is deleted,
    /// nothing reaches `failed/` (which would outlive a recording kept for
    /// this run), and the original stays kept, as it was, for another try.
    #[test]
    fn transcribe_anyway_that_cannot_be_saved_keeps_the_original_and_nothing_in_failed() {
        for keeping in [Keeping::Saved, Keeping::ThisRunOnly] {
            let test = TestCore::new();
            change_settings(&test.core, |settings| {
                settings.history_enabled = true;
                settings.save_audio_clips = true;
            });
            test.core.backend().db().unwrap().fail_transcript_saves();
            let model = crate::models::catalog_model(crate::models::DEFAULT_MODEL_ID).unwrap();
            let models = crate::model_manager::models_dir(test.core.host().as_ref());
            fs::create_dir_all(&models).unwrap();
            fs::write(models.join(model.filename), b"not a model").unwrap();
            keep_a_recording(&test.core, keeping, 0);
            let dirs = test.core.backend().dirs().clone();
            let session_id = format!("{}{}", recording_file::COPY_PREFIX, "test");
            test.core
                .backend()
                .incremental()
                .insert_finished(&session_id, "Turn left at the light.");

            let result = transcribe_nothing_heard_as(&test.core, session_id)
                .unwrap()
                .expect("transcribed");

            assert!(
                matches!(result.status, DictationStatus::NotSaved),
                "{keeping:?}"
            );
            assert_eq!(files_in(&dirs.failed_recordings()), 0, "{keeping:?}");
            assert_eq!(files_in(&dirs.temp_recordings()), 0, "{keeping:?}");
            assert_eq!(kept_where(&dirs), Some(keeping), "still kept");
            let (audio, _) = last(&dirs).expect("still kept");
            assert_eq!(fs::read(audio).unwrap(), b"RIFF-kept", "{keeping:?}");
            assert_eq!(
                test.core
                    .backend()
                    .last_transcript()
                    .unwrap()
                    .map(|last| last.text),
                Some("Turn left at the light.".to_string())
            );
            test.core.shutdown();
        }
    }

    /// "Transcribe anyway" that hears nothing again: its copy goes, the
    /// original stays kept where it was, and nothing reaches `failed/`, even
    /// when the kept folders can't be written to (History off here).
    #[test]
    fn transcribe_anyway_that_hears_nothing_leaves_the_original_kept() {
        let test = TestCore::new();
        change_settings(&test.core, |settings| settings.history_enabled = false);
        let dirs = test.core.backend().dirs().clone();
        keep_a_recording(&test.core, Keeping::ThisRunOnly, 0);
        let copy = dirs.temp_recordings().join("copy.wav");
        fs::create_dir_all(dirs.temp_recordings()).unwrap();

        fs::write(&copy, b"RIFF-kept").unwrap();
        let cleanup = WavCleanup::new(copy.clone());
        assert!(keep_nothing_heard(
            &test.core,
            &recording_at(&copy, true),
            &copy,
            &cleanup
        ));
        assert!(!copy.exists(), "the copy is gone");
        let (audio, _) = last(&dirs).expect("the original is still kept");
        assert!(audio.starts_with(&dirs.cache_dir));
        assert_eq!(fs::read(audio).unwrap(), b"RIFF-kept");
        assert_eq!(files_in(&dirs.failed_recordings()), 0);

        // With nothing kept any more (cleared meanwhile): not recoverable,
        // and still nothing in `failed/`.
        crate::nothing_heard::forget(&dirs);
        fs::write(&copy, b"RIFF-kept").unwrap();
        assert!(!keep_nothing_heard(
            &test.core,
            &recording_at(&copy, true),
            &copy,
            &WavCleanup::new(copy.clone())
        ));
        assert!(!copy.exists());
        assert_eq!(files_in(&dirs.failed_recordings()), 0);
        test.core.shutdown();
    }

    /// A no-voice verdict never deletes a recording: when it can be neither
    /// kept nor quarantined, the WAV stays where it is, whatever the
    /// dictation's clean-up does afterwards.
    #[test]
    fn a_recording_that_cannot_be_kept_or_quarantined_stays_in_place() {
        let test = TestCore::new();
        let dirs = test.core.backend().dirs().clone();
        for blocked in [
            dirs.data_dir.join("nothing-heard"),
            dirs.cache_dir.join("nothing-heard"),
            dirs.failed_recordings(),
        ] {
            fs::create_dir_all(blocked.parent().unwrap()).unwrap();
            let _ = fs::remove_dir_all(&blocked);
            fs::write(&blocked, b"a file where the folder goes").unwrap();
        }
        let wav = test.dir.path().join("session.wav");
        fs::write(&wav, b"RIFF-said").unwrap();
        let cleanup = WavCleanup::new(wav.clone());

        assert!(!keep_nothing_heard(
            &test.core,
            &recording_at(&wav, false),
            &wav,
            &cleanup
        ));
        cleanup.remove();

        assert_eq!(fs::read(&wav).unwrap(), b"RIFF-said");
        test.core.shutdown();
    }

    /// A failed dictation that cannot join the failed recordings (a full
    /// disk, no permission) is the only copy of what was said: it stays
    /// where it is with its marker, no sweep of old temp files takes it, and
    /// a later start keeps it once the folder can be written.
    #[test]
    fn a_failed_dictation_that_cannot_be_moved_stays_for_a_later_start() {
        let test = TestCore::new();
        let backend = test.core.backend();
        let dirs = backend.dirs().clone();
        let failed = dirs.failed_recordings();
        fs::create_dir_all(&dirs.data_dir).unwrap();
        fs::write(&failed, b"a file where the folder goes").unwrap();
        let temp = dirs.temp_recordings();
        fs::create_dir_all(&temp).unwrap();
        let wav = temp.join("s1.wav");
        fs::write(&wav, b"RIFF-said").unwrap();
        let marker = crate::recording_file::pending_marker(&temp, "s1");
        fs::write(&marker, b"").unwrap();

        keep_failed_recording(
            &dirs.data_dir,
            &wav,
            "s1",
            "engine failed",
            &WavCleanup::new(wav.clone()),
        );
        assert_eq!(fs::read(&wav).unwrap(), b"RIFF-said");
        assert!(marker.exists());

        // Days later, the folder still blocked: the sweep leaves it.
        let days_ago = std::time::SystemTime::now() - Duration::from_secs(3 * 24 * 60 * 60);
        for file in [&wav, &marker] {
            fs::File::options()
                .write(true)
                .open(file)
                .unwrap()
                .set_modified(days_ago)
                .unwrap();
        }
        crate::data_hygiene::run_startup_maintenance(backend, None, false);
        assert!(wav.exists() && marker.exists());

        // The folder can be written again: a later start keeps it there.
        fs::remove_file(&failed).unwrap();
        backend.set_started(std::time::SystemTime::now() + Duration::from_secs(60 * 60));
        crate::data_hygiene::run_startup_maintenance(backend, None, false);
        assert_eq!(fs::read(failed.join("s1.wav")).unwrap(), b"RIFF-said");
        assert!(!wav.exists() && !marker.exists());
        test.core.shutdown();
    }

    /// "Transcribe anyway" saves a clip only for a recording kept with the
    /// app's data; a normal dictation is not affected.
    #[test]
    fn transcribe_anyway_saves_a_clip_only_for_a_saved_recording() {
        let test = TestCore::new();
        let dirs = test.core.backend().dirs().clone();
        let wav = test.dir.path().join("copy.wav");

        keep_a_recording(&test.core, Keeping::ThisRunOnly, 0);
        assert_eq!(kept_where(&dirs), Some(Keeping::ThisRunOnly));
        assert!(!clip_allowed(&recording_at(&wav, true), &dirs));
        assert!(clip_allowed(&recording_at(&wav, false), &dirs));

        keep_a_recording(&test.core, Keeping::Saved, 0);
        assert!(clip_allowed(&recording_at(&wav, true), &dirs));
        test.core.shutdown();
    }

    /// Retention while Scribe runs: saving a dictation trims History to its
    /// window, and a saved "Nothing heard" recording past it goes too.
    #[test]
    fn saving_a_dictation_expires_a_saved_recording_past_the_window() {
        let test = TestCore::new();
        let dirs = test.core.backend().dirs().clone();
        let settings = AppSettings {
            history_retention_days: Some(7),
            ..AppSettings::default()
        };
        let save = |text: &str| {
            let transcript =
                Transcript::new_last_buffer(text, Some(900), None, None).expect("text");
            save_and_announce(
                test.core.backend(),
                test.core.host().as_ref(),
                || {},
                &settings,
                &recording_at(&test.dir.path().join("x.wav"), false),
                transcript,
                None,
                None,
                "base.en".to_string(),
                5,
            )
        };

        keep_a_recording(&test.core, Keeping::Saved, 6);
        save("inside the window");
        assert!(last(&dirs).is_some());

        keep_a_recording(&test.core, Keeping::Saved, 8);
        save("past the window");
        assert!(last(&dirs).is_none());
        test.core.shutdown();
    }

    /// Every saved dictation cleans up the copies "Copy audio" made: with
    /// History off it deletes the last one's recording, and an hour after
    /// the copy the copy goes too.
    #[test]
    fn saving_a_dictation_takes_the_voice_file_of_a_recording_that_is_gone() {
        for history_enabled in [true, false] {
            let test = TestCore::new();
            let state = test.core.backend();
            let settings = AppSettings {
                history_enabled,
                history_retention_days: Some(30),
                ..AppSettings::default()
            };
            // The save reads the window from the stored settings.
            state.db().unwrap().save_settings(&settings).unwrap();
            // Past the window, for the round with History on.
            let mut before = Transcript::new_last_buffer("before", None, None, None).unwrap();
            before.created_at -= chrono::Duration::days(40);
            let clip = clip_path(state.dirs(), &before.id);
            fs::create_dir_all(state.dirs().clips()).unwrap();
            fs::write(&clip, b"RIFF").unwrap();
            before.audio_path = Some(clip.to_string_lossy().into_owned());
            if history_enabled {
                state.db().unwrap().save_note_transcript(&before).unwrap();
            } else {
                let db = state.db().unwrap();
                db.save_last_transcript_with_history(&before, false)
                    .unwrap();
            }
            let copy = crate::voice_files::make(state.dirs(), &before).unwrap();
            let hours_ago = |hours: u64| {
                let open = fs::File::options().write(true).open(&copy).unwrap();
                let then = std::time::SystemTime::now() - Duration::from_secs(hours * 60 * 60);
                open.set_modified(then).unwrap();
            };
            let save = || {
                save_and_announce(
                    state,
                    test.core.host().as_ref(),
                    || {},
                    &settings,
                    &recording_at(&test.dir.path().join("x.wav"), false),
                    Transcript::new_last_buffer("next", None, None, None).unwrap(),
                    None,
                    None,
                    "base.en".to_string(),
                    5,
                )
            };

            save();
            assert!(!clip.exists());
            assert!(copy.exists(), "just copied");
            hours_ago(2);
            save();
            assert!(!copy.exists(), "history: {history_enabled}");
            test.core.shutdown();
        }
    }
}

/// Text arrives without waiting for a slow voice detector unless the
/// detector's answer could hold it back, on a real engine: the transcript
/// comes from a finished incremental session (no speech model), the loudness
/// gate passes, and the detector is held until the test releases it.
#[cfg(test)]
pub(crate) mod voice_wait_tests {
    use super::*;
    use crate::core::{test_core::TestCore, CoreParts};
    use crate::dictation_worker::Intent;
    use crate::host::RecordingHost;
    use crate::send_voice::{self, NoVoice, VoiceSendEvent};
    use crate::settings::OutputMode;
    use global_hotkey::hotkey::HotKey;
    use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};

    struct Held {
        test: TestCore,
        release: Sender<()>,
        answered: Receiver<Verdict>,
        result: Receiver<Result<Option<DictationResult>, CommandError>>,
        wav: PathBuf,
        /// The recording's bytes, read before the dictation started.
        bytes: Vec<u8>,
        /// The WAV held open the way the real tool holds it on Windows.
        open: Option<HeldOpen>,
    }

    /// The recording WAV held open as whisper-vad-speech-segments holds it
    /// on Windows: read access, read sharing only, so Scribe's move or delete
    /// of it fails until it lets go. On Unix, where an open file never stops
    /// a delete, its folder is made read-only instead, which fails them the
    /// same way.
    struct HeldOpen {
        #[cfg(windows)]
        _file: fs::File,
        #[cfg(unix)]
        dir: PathBuf,
    }

    impl HeldOpen {
        /// `None` when the hold cannot work here (tests run as root).
        fn hold(wav: &Path) -> Option<Self> {
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                const FILE_SHARE_READ: u32 = 1;
                let file = fs::OpenOptions::new()
                    .read(true)
                    .share_mode(FILE_SHARE_READ)
                    .open(wav)
                    .unwrap();
                Some(Self { _file: file })
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let dir = wav.parent().unwrap().to_path_buf();
                fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
                let held = Self { dir };
                let probe = held.dir.join("probe");
                if fs::write(&probe, b"").is_ok() {
                    let _ = fs::remove_file(probe);
                    return None;
                }
                Some(held)
            }
        }
    }

    #[cfg(unix)]
    impl Drop for HeldOpen {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o755));
        }
    }

    /// Starts a dictation whose model wrote `text` and whose voice detector
    /// (answering `detector` once released) is held.
    fn dictate_with_held_detector(text: &str, detector: Duration) -> Held {
        dictate(text, detector, true, false)
    }

    /// [`dictate_with_held_detector`] with "Save audio clips" at `clips`,
    /// and the WAV held open by the detector when `held_open`.
    fn dictate(text: &str, detector: Duration, clips: bool, held_open: bool) -> Held {
        dictate_as(text, detector, clips, held_open, false, None)
    }

    /// [`dictate`] of a note when `note`, stopped dead at `kill`.
    fn dictate_as(
        text: &str,
        detector: Duration,
        clips: bool,
        held_open: bool,
        note: bool,
        kill: Option<KillAt>,
    ) -> Held {
        dictate_prepared(text, detector, clips, held_open, note, kill, |_, _| {})
    }

    /// A finished recording (of a note when `note`) whose model wrote `text`,
    /// with "Save audio clips" at `clips`, and `prepare` given the settings to
    /// change and the database.
    fn recorded(
        text: &str,
        clips: bool,
        note: bool,
        prepare: impl FnOnce(&mut AppSettings, &crate::db::Database),
    ) -> (TestCore, RecordingResult) {
        let test = TestCore::new();
        let core = &test.core;
        {
            let db = core.backend().db().unwrap();
            let mut settings = db.get_settings().unwrap();
            // Saved, never pasted: no clipboard or window in tests.
            settings.output_mode = OutputMode::SaveOnly;
            settings.history_enabled = true;
            settings.save_audio_clips = clips;
            prepare(&mut settings, &db);
            db.save_settings(&settings).unwrap();
        }
        if clips {
            // Clips were saved before: the folder is there.
            fs::create_dir_all(core.backend().dirs().clips()).unwrap();
        }
        // The selected model's file must exist; it is never run.
        let model = crate::models::catalog_model(crate::models::DEFAULT_MODEL_ID).unwrap();
        let models = crate::model_manager::models_dir(core.host().as_ref());
        fs::create_dir_all(&models).unwrap();
        fs::write(models.join(model.filename), b"not a model").unwrap();

        // A second of loud tone: the loudness gate passes. In the temp
        // recordings folder, where the start-up maintenance looks.
        let recordings = core.backend().dirs().temp_recordings();
        fs::create_dir_all(&recordings).unwrap();
        let wav = recordings.join("recording.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&wav, spec).unwrap();
        for index in 0..16_000 {
            let sample = (index as f32 * 220.0 * std::f32::consts::TAU / 16_000.0).sin() * 0.3;
            writer
                .write_sample((sample * i16::MAX as f32) as i16)
                .unwrap();
        }
        writer.finalize().unwrap();
        // Marked as the recording writer marks a dictation's recording.
        fs::write(
            crate::recording_file::pending_marker(&recordings, "recording"),
            b"",
        )
        .unwrap();

        let session_id = uuid::Uuid::new_v4().to_string();
        core.backend()
            .incremental()
            .insert_finished(&session_id, text);

        let recording = RecordingResult {
            session_id,
            status: RecordingResultStatus::Completed,
            wav_path: Some(wav.to_string_lossy().into_owned()),
            duration_ms: 1_000,
            sample_rate: 16_000,
            channels: 1,
            bits_per_sample: 16,
            bytes_written: None,
            reason: None,
            started_at: Utc::now(),
            stopped_at: Utc::now(),
            times: None,
            is_note: note,
            is_transform: false,
            disconnected: false,
            digital_silence: false,
            forced: false,
            start_cue_played: true,
        };
        (test, recording)
    }

    /// What a whole dictation saves in History when the model wrote `text`
    /// and replacements.txt has `rules`.
    pub(crate) fn saved_text(text: &str, rules: &[crate::text_replace::TextReplacement]) -> String {
        let (test, recording) = recorded(text, false, false, |_, _| {});
        let core = &test.core;
        core.replacements().add(rules).unwrap();
        *core.backend().test_voice_detector.lock().unwrap() = Some(Ok(Duration::from_secs(1)));
        let result = transcribe_recording(core, recording).unwrap();
        core.shutdown();
        result.expect("the dictation was saved").transcript.text
    }

    /// The engine after a whole dictation (a note when `note`) that was only
    /// saved, of which the model wrote `text`, with `rules` in
    /// replacements.txt.
    pub(crate) fn dictated(
        text: &str,
        rules: &[crate::text_replace::TextReplacement],
        note: bool,
    ) -> TestCore {
        let (test, recording) = recorded(text, false, note, |_, _| {});
        let core = &test.core;
        core.replacements().add(rules).unwrap();
        *core.backend().test_voice_detector.lock().unwrap() = Some(Ok(Duration::from_secs(1)));
        let result = transcribe_recording(core, recording).unwrap();
        result.expect("the dictation was saved");
        test
    }

    /// [`dictate_as`], with `prepare` given the settings to change and the
    /// database before the dictation starts.
    fn dictate_prepared(
        text: &str,
        detector: Duration,
        clips: bool,
        held_open: bool,
        note: bool,
        kill: Option<KillAt>,
        prepare: impl FnOnce(&mut AppSettings, &crate::db::Database),
    ) -> Held {
        let (test, recording) = recorded(text, clips, note, prepare);
        let core = test.core.clone();
        *core.backend().test_kill_at.lock().unwrap() = kill;
        *core.backend().test_voice_detector.lock().unwrap() = Some(Ok(detector));
        let (release, released) = channel();
        let (answer, answered) = channel();
        *core.backend().test_voice_detector_hold.lock().unwrap() = Some(DetectorHold {
            release: released,
            answered: answer,
        });
        let wav = PathBuf::from(recording.wav_path.as_deref().unwrap());
        let bytes = fs::read(&wav).unwrap();
        let open = if held_open {
            HeldOpen::hold(&wav)
        } else {
            None
        };
        let (done, result) = channel();
        let worker = core.clone();
        thread::spawn(move || {
            let _ = done.send(transcribe_requested_recording(
                &worker,
                recording,
                Instant::now(),
            ));
        });
        Held {
            test,
            release,
            answered,
            result,
            wav,
            bytes,
            open,
        }
    }

    /// Waits for a dictation that must not wait for its detector.
    fn output_at_once(held: &Held) -> DictationResult {
        match held.result.recv_timeout(Duration::from_secs(5)) {
            Ok(result) => result.unwrap().expect("the dictation was saved"),
            Err(_) => {
                let _ = held.release.send(());
                panic!("the text waited for the voice detector");
            }
        }
    }

    fn events_named(test: &TestCore, name: &str) -> usize {
        test.host
            .events()
            .iter()
            .filter(|event| event.name() == name)
            .count()
    }

    /// Real words: saved (and, in a pasting mode, pasted) while the detector
    /// is still running. Its "no voice" answer, arriving after, changes
    /// nothing: the text stays in History once, nothing is announced again,
    /// and the recording's audio clip stays.
    #[test]
    fn real_words_are_output_without_waiting_and_a_late_no_voice_changes_nothing() {
        let held = dictate_with_held_detector("Turn left at the light.", Duration::ZERO);
        let result = match held.result.recv_timeout(Duration::from_secs(5)) {
            Ok(result) => result,
            Err(_) => {
                let _ = held.release.send(());
                panic!("the text waited for the voice detector");
            }
        };
        let result = result.unwrap().expect("the dictation was saved");
        assert!(matches!(result.status, DictationStatus::Saved));
        assert_eq!(result.transcript.text, "Turn left at the light.");
        let clip = PathBuf::from(result.transcript.audio_path.clone().expect("a clip"));
        assert!(clip.is_file());
        // The detector had not answered when the text was output.
        assert!(matches!(
            held.answered.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));

        // Now it answers: no voice.
        held.release.send(()).unwrap();
        let late = held
            .answered
            .recv_timeout(Duration::from_secs(5))
            .expect("the speech check still finishes");
        assert_eq!(late, Verdict::NoVoiceHeard);

        let backend = held.test.core.backend();
        let saved = backend
            .db()
            .unwrap()
            .get_transcript_by_id(&result.transcript.id)
            .unwrap();
        assert!(saved.is_some(), "still in History");
        assert_eq!(
            backend.last_transcript().unwrap().map(|last| last.id),
            Some(result.transcript.id.clone())
        );
        assert_eq!(events_named(&held.test, "scribe:dictation-transcribed"), 1);
        assert_eq!(events_named(&held.test, "scribe:dictation-empty"), 0);
        assert!(crate::nothing_heard::last(backend.dirs()).is_none());
        assert!(clip.is_file(), "the late verdict deleted nothing");
        held.test.core.shutdown();
    }

    /// The model's words for silence still wait for the detector, and its
    /// "no voice" answer holds them back with the audio kept.
    #[test]
    fn words_for_silence_wait_and_no_voice_holds_them_back_keeping_the_audio() {
        let held = dictate_with_held_detector("Thank you.", Duration::ZERO);
        assert!(
            matches!(
                held.result.recv_timeout(Duration::from_millis(300)),
                Err(RecvTimeoutError::Timeout)
            ),
            "words for silence must wait for the detector"
        );
        held.release.send(()).unwrap();
        assert_eq!(
            held.answered.recv_timeout(Duration::from_secs(5)).unwrap(),
            Verdict::NoVoiceHeard
        );
        let result = held
            .result
            .recv_timeout(Duration::from_secs(5))
            .expect("the dictation finishes once the detector answers");
        assert!(result.unwrap().is_none(), "held back");

        let backend = held.test.core.backend();
        assert!(backend.last_transcript().unwrap().is_none());
        assert_eq!(events_named(&held.test, "scribe:dictation-transcribed"), 0);
        let empty = held
            .test
            .host
            .events()
            .into_iter()
            .find_map(|event| match event {
                CoreEvent::DictationEmpty(payload) => Some(payload),
                _ => None,
            })
            .expect("\"Nothing heard\"");
        assert!(empty.recoverable, "offers Transcribe anyway");
        let (kept, _) = crate::nothing_heard::last(backend.dirs()).expect("the audio is kept");
        assert!(kept.is_file());
        assert!(!held.wav.exists() || held.wav == kept);
        held.test.core.shutdown();
    }

    /// A noise word ("Okay.") waits too; when the detector hears a voice, it
    /// is typed and saved.
    #[test]
    fn a_noise_word_waits_and_is_saved_when_the_detector_hears_a_voice() {
        let held = dictate_with_held_detector("Okay.", Duration::from_millis(400));
        assert!(matches!(
            held.result.recv_timeout(Duration::from_millis(300)),
            Err(RecvTimeoutError::Timeout)
        ));
        held.release.send(()).unwrap();
        assert_eq!(
            held.answered.recv_timeout(Duration::from_secs(5)).unwrap(),
            Verdict::Speech
        );
        let result = held
            .result
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap()
            .expect("saved");
        assert_eq!(result.transcript.text, "Okay.");
        assert!(result
            .transcript
            .audio_path
            .is_some_and(|clip| Path::new(&clip).is_file()));
        held.test.core.shutdown();
    }

    /// The detector holds the WAV open while the dictation moves it into
    /// `clips/` (it falls back to a copy) or deletes it ("Save audio clips"
    /// off): both fail. Once the detector lets go, the temp copy is removed,
    /// never left for the next day's sweep, and with clips off no copy of a
    /// recording the user chose not to keep stays on disk.
    #[test]
    fn a_temp_wav_the_detector_held_open_is_removed_once_it_lets_go() {
        for clips in [false, true] {
            let mut held = dictate("Turn left at the light.", Duration::ZERO, clips, true);
            if held.open.is_none() {
                eprintln!("skipped: a read-only folder does not stop root");
                let _ = held.release.send(());
                held.test.core.shutdown();
                return;
            }
            let result = output_at_once(&held);
            assert!(
                held.wav.exists(),
                "the dictation could not remove it meanwhile"
            );
            if clips {
                let clip = result.transcript.audio_path.clone().expect("a clip");
                assert!(Path::new(&clip).is_file(), "the clip was saved by a copy");
            } else {
                assert!(result.transcript.audio_path.is_none());
            }

            // The detector lets go of the file and answers.
            drop(held.open.take());
            held.release.send(()).unwrap();
            held.answered
                .recv_timeout(Duration::from_secs(5))
                .expect("the speech check finishes");
            // The reaper alone removes it: nothing here stops the check.
            let deadline = Instant::now() + Duration::from_secs(5);
            while held.wav.exists() {
                assert!(
                    Instant::now() < deadline,
                    "the temp WAV stayed after the detector let it go (clips {clips})"
                );
                thread::sleep(Duration::from_millis(5));
            }
            held.test.core.shutdown();
        }
    }

    /// What a start an hour after the dictation keeps from `recordings`,
    /// into a failed recordings folder of its own: the names kept.
    fn kept_at_the_next_start(held: &Held) -> Vec<String> {
        let data = held.test.dir.path().join("next-start");
        crate::recording_file::keep_interrupted_recordings(
            held.wav.parent().unwrap(),
            &data,
            None,
            std::time::SystemTime::now() + Duration::from_secs(60 * 60),
        );
        let mut names: Vec<String> = fs::read_dir(data.join("failed"))
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// Lets the held voice check finish, so the dictation's files settle.
    fn settle(held: &Held) {
        let _ = held.release.send(());
        let _ = held.answered.recv_timeout(Duration::from_secs(5));
        let _ = held.result.recv_timeout(Duration::from_secs(5));
    }

    /// A dictation whose result reached the person leaves nothing for the
    /// next start: its recording and its marker are gone.
    #[test]
    fn a_dictation_that_finished_leaves_nothing_for_the_next_start() {
        let held = dictate("Turn left at the light.", Duration::ZERO, false, false);
        output_at_once(&held);
        settle(&held);
        assert!(!held.wav.exists());
        assert!(!held.wav.with_extension("pending").exists());
        assert!(kept_at_the_next_start(&held).is_empty());
        held.test.core.shutdown();
    }

    /// Saved, then killed before its marker was cleared: the next start
    /// keeps the recording once with the failed recordings, a duplicate of
    /// what was saved, which is the error allowed (never a loss).
    #[test]
    fn a_kill_after_the_save_before_the_clear_keeps_one_copy() {
        let held = dictate_as(
            "Turn left at the light.",
            Duration::ZERO,
            false,
            false,
            false,
            Some(KillAt::BeforeClear),
        );
        settle(&held);
        let saved = held.test.core.backend().last_transcript().unwrap();
        assert_eq!(
            saved.map(|last| last.text),
            Some("Turn left at the light.".to_string())
        );
        assert_eq!(kept_at_the_next_start(&held), ["recording.wav"]);
        assert!(!held.wav.with_extension("pending").exists());
        held.test.core.shutdown();
    }

    /// A note killed before its save: the next start keeps its recording,
    /// byte for byte, so the words are never lost to the sweep.
    #[test]
    fn a_note_killed_before_its_save_is_kept() {
        let held = dictate_as(
            "Buy milk.",
            Duration::ZERO,
            false,
            false,
            true,
            Some(KillAt::BeforeSave),
        );
        let bytes = fs::read(&held.wav).unwrap();
        settle(&held);
        assert!(held.wav.exists(), "the kill left the recording");
        assert_eq!(kept_at_the_next_start(&held), ["recording.wav"]);
        let kept = held
            .test
            .dir
            .path()
            .join("next-start")
            .join("failed")
            .join("recording.wav");
        assert_eq!(fs::read(kept).unwrap(), bytes);
        held.test.core.shutdown();
    }

    /// What is left after a next start a day later, in the dictation's own
    /// data folder: interrupted recordings kept in `failed/`, then the
    /// orphaned-clip sweep (its one-hour grace long past) over `clips/`.
    struct NextStart {
        /// `failed/`: name and bytes of each file.
        failed: Vec<(String, Vec<u8>)>,
        /// `clips/`: path and bytes of each file.
        clips: Vec<(PathBuf, Vec<u8>)>,
        /// The clip paths the database points at, each once.
        referenced: Vec<String>,
    }

    fn next_start_a_day_later(held: &Held) -> NextStart {
        let backend = held.test.core.backend();
        let dirs = backend.dirs();
        let later = std::time::SystemTime::now() + Duration::from_secs(24 * 60 * 60);
        let kept = crate::recording_file::keep_interrupted_recordings(
            held.wav.parent().unwrap(),
            &dirs.data_dir,
            None,
            later,
        );
        // As `data_hygiene::run_startup_maintenance` does.
        if kept > 0 {
            backend.set_started(later);
            forget_clips_never_moved(backend);
        }
        let mut referenced = backend.db().unwrap().referenced_clip_paths().unwrap();
        crate::data_hygiene::set_orphan_clips_aside(
            dirs,
            &referenced,
            None,
            later,
            chrono::Local::now().date_naive(),
        );
        // History and the Last Transcript Buffer point at the same clip.
        referenced.sort();
        referenced.dedup();
        let files = |dir: PathBuf| -> Vec<(PathBuf, Vec<u8>)> {
            let mut files: Vec<_> = fs::read_dir(dir)
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|entry| (entry.path(), fs::read(entry.path()).unwrap()))
                        .collect()
                })
                .unwrap_or_default();
            files.sort();
            files
        };
        NextStart {
            failed: files(dirs.failed_recordings())
                .into_iter()
                .map(|(path, bytes)| {
                    (
                        path.file_name().unwrap().to_string_lossy().into_owned(),
                        bytes,
                    )
                })
                .collect(),
            clips: files(dirs.clips()),
            referenced,
        }
    }

    /// With "Save audio clips" on, a kill at each point between the
    /// finished recording and the saved History row (and the clear after
    /// it) never loses the audio to the orphaned-clip sweep: after the next
    /// start it is in `failed/` or a clip History points at, byte for byte.
    /// A kill halfway through a copy into `clips/` (another volume) leaves
    /// nothing under the clip's name, and its broken-off copy is swept. No
    /// saved reference is left pointing at a clip that is not there.
    #[test]
    fn with_clips_on_a_kill_at_any_point_keeps_the_audio() {
        for kill in [
            KillAt::BeforeSave,
            KillAt::AfterSave,
            KillAt::MidClipCopy,
            KillAt::BeforeClear,
        ] {
            let held = dictate_as(
                "Turn left at the light.",
                Duration::ZERO,
                true,
                false,
                false,
                Some(kill),
            );
            settle(&held);
            let saved = held.test.core.backend().last_transcript().unwrap();
            if kill == KillAt::MidClipCopy {
                let target = PathBuf::from(saved.as_ref().unwrap().audio_path.clone().unwrap());
                assert!(!target.exists(), "nothing under the clip's own name");
                assert!(clip_copy_name(&target).is_file(), "the copy broke off");
            }
            let next = next_start_a_day_later(&held);
            match kill {
                // Not saved, or saved before its clip was moved: the
                // recording is kept in `failed/`, no clip exists, and the
                // saved row no longer points at one.
                KillAt::BeforeSave | KillAt::AfterSave | KillAt::MidClipCopy => {
                    assert_eq!(
                        saved.is_some(),
                        kill != KillAt::BeforeSave,
                        "{kill:?}: saved only after the save"
                    );
                    assert!(next.referenced.is_empty(), "{kill:?}");
                    if let Some(saved) = saved {
                        let row = held
                            .test
                            .core
                            .backend()
                            .db()
                            .unwrap()
                            .get_transcript_by_id(&saved.id)
                            .unwrap()
                            .expect("in History");
                        assert_eq!(row.audio_path, None, "{kill:?}");
                    }
                    assert_eq!(
                        next.failed,
                        [("recording.wav".to_string(), held.bytes.clone())],
                        "{kill:?}"
                    );
                    assert!(next.clips.is_empty(), "{kill:?}: no clip was made");
                }
                // Saved and moved: the clip stays, pointed at, and the next
                // start keeps nothing more.
                KillAt::BeforeClear => {
                    let saved = saved.expect("saved");
                    let clip = saved.audio_path.expect("the row points at its clip");
                    assert_eq!(next.clips, [(PathBuf::from(&clip), held.bytes.clone())]);
                    assert_eq!(next.referenced, [clip]);
                    assert!(next.failed.is_empty());
                }
            }
            held.test.core.shutdown();
        }
    }

    /// A normal dictation, with "Save audio clips" on: exactly one clip,
    /// the recording byte for byte, pointed at by History and the result;
    /// nothing in `failed/`, no marker, no temp WAV. Off: no clip at all.
    #[test]
    fn a_finished_dictation_leaves_one_referenced_clip_only_with_clips_on() {
        for clips in [false, true] {
            let held = dictate("Turn left at the light.", Duration::ZERO, clips, false);
            let result = output_at_once(&held);
            settle(&held);
            let next = next_start_a_day_later(&held);
            assert!(!held.wav.exists());
            assert!(!held.wav.with_extension("pending").exists());
            assert!(next.failed.is_empty(), "clips {clips}");
            let saved = held
                .test
                .core
                .backend()
                .db()
                .unwrap()
                .get_transcript_by_id(&result.transcript.id)
                .unwrap()
                .expect("in History");
            assert_eq!(saved.audio_path, result.transcript.audio_path);
            if clips {
                let clip = result.transcript.audio_path.clone().expect("a clip");
                assert_eq!(
                    PathBuf::from(&clip),
                    clip_path(held.test.core.backend().dirs(), &result.transcript.id)
                );
                assert_eq!(next.clips, [(PathBuf::from(&clip), held.bytes.clone())]);
                assert_eq!(next.referenced, [clip]);
            } else {
                assert_eq!(result.transcript.audio_path, None);
                assert!(next.clips.is_empty());
                assert!(next.referenced.is_empty());
            }
            held.test.core.shutdown();
        }
    }

    /// The History save fails (the database refuses new rows) for a text
    /// that never reached the person's app: a note, and a dictation in
    /// "Save only" (never pasted). Its recording is moved into the failed
    /// recordings byte for byte, with no marker and no temp WAV left, and
    /// the notice says so; the text stays for Paste last (Copy last).
    #[test]
    fn a_failed_save_of_a_text_not_pasted_keeps_the_recording() {
        for note in [true, false] {
            let held = dictate_prepared(
                "Buy milk.",
                Duration::ZERO,
                false,
                false,
                note,
                None,
                |_, db| db.fail_transcript_saves(),
            );
            let result = output_at_once(&held);
            settle(&held);
            assert!(matches!(result.status, DictationStatus::NotSaved));
            let backend = held.test.core.backend();
            assert!(!held.wav.exists());
            assert!(!held.wav.with_extension("pending").exists());
            let failed = backend.dirs().failed_recordings();
            let kept: Vec<_> = fs::read_dir(&failed).unwrap().flatten().collect();
            assert_eq!(kept.len(), 1, "note {note}");
            assert_eq!(fs::read(kept[0].path()).unwrap(), held.bytes, "note {note}");
            let notice = held
                .test
                .host
                .events()
                .into_iter()
                .find_map(|event| match event {
                    CoreEvent::DictationSaveFailed(payload) => Some(payload.message),
                    _ => None,
                })
                .expect("the save failure is announced");
            assert!(
                notice.ends_with("and its recording is kept in Failed recordings."),
                "{notice}"
            );
            assert_eq!(
                backend.last_transcript().unwrap().map(|last| last.text),
                Some("Buy milk.".to_string())
            );
            // Nothing for the next start to keep a second time.
            assert!(kept_at_the_next_start(&held).is_empty());
            held.test.core.shutdown();
        }
    }

    /// History switched off is not a failed save: the dictation is saved to
    /// the Last Transcript Buffer, and its recording goes as before, with
    /// nothing in the failed recordings, even though History rows can't be
    /// saved.
    #[test]
    fn with_history_off_a_dictation_is_saved_and_nothing_is_kept() {
        let held = dictate_prepared(
            "Turn left at the light.",
            Duration::ZERO,
            false,
            false,
            false,
            None,
            |settings, db| {
                settings.history_enabled = false;
                db.fail_transcript_saves();
            },
        );
        let result = output_at_once(&held);
        settle(&held);
        assert!(matches!(result.status, DictationStatus::Saved));
        assert!(!held.wav.exists());
        assert!(!held.test.core.backend().dirs().failed_recordings().exists());
        assert_eq!(events_named(&held.test, "scribe:dictation-save-failed"), 0);
        held.test.core.shutdown();
    }

    /// The start-up repair of a reference to a clip that was never moved
    /// runs only at a start that kept an interrupted recording: a start
    /// that keeps none (the recording too young to be taken) leaves History
    /// alone. At the start that keeps it, the missing clip's reference goes
    /// (History and the Last Transcript Buffer) and a clip that is there
    /// keeps its reference and its file.
    #[test]
    fn a_reference_to_a_clip_never_moved_is_cleared_only_at_a_start_that_kept_one() {
        let held = dictate_as(
            "Turn left at the light.",
            Duration::ZERO,
            true,
            false,
            false,
            Some(KillAt::AfterSave),
        );
        settle(&held);
        let backend = held.test.core.backend();
        let dirs = backend.dirs().clone();
        let id = backend.last_transcript().unwrap().expect("saved").id;
        let missing = clip_path(&dirs, &id).to_string_lossy().into_owned();
        assert!(!Path::new(&missing).exists());
        // Another dictation whose clip is there.
        let present = Transcript::new_last_buffer("Kept clip.", Some(900), None, None).unwrap();
        let present_clip = clip_path(&dirs, &present.id);
        fs::create_dir_all(dirs.clips()).unwrap();
        fs::write(&present_clip, b"RIFF clip").unwrap();
        {
            let mut row = present.clone();
            row.audio_path = Some(present_clip.to_string_lossy().into_owned());
            let db = backend.db().unwrap();
            db.save_note_transcript(&row).unwrap();
        }
        let audio_of = |id: &str| {
            backend
                .db()
                .unwrap()
                .get_transcript_by_id(id)
                .unwrap()
                .unwrap()
                .audio_path
        };

        // A start now: the recording is too young to be taken, so nothing
        // is kept and History is not looked at.
        crate::data_hygiene::run_startup_maintenance(backend, None, false);
        assert!(held.wav.exists());
        assert_eq!(audio_of(&id), Some(missing.clone()));

        // A start an hour later keeps it and repairs the reference.
        backend.set_started(std::time::SystemTime::now() + Duration::from_secs(60 * 60));
        crate::data_hygiene::run_startup_maintenance(backend, None, false);
        assert!(!held.wav.exists());
        assert_eq!(
            fs::read(dirs.failed_recordings().join("recording.wav")).unwrap(),
            held.bytes
        );
        assert_eq!(audio_of(&id), None);
        assert_eq!(backend.last_transcript().unwrap().unwrap().audio_path, None);
        assert_eq!(
            audio_of(&present.id),
            Some(present_clip.to_string_lossy().into_owned())
        );
        assert_eq!(fs::read(&present_clip).unwrap(), b"RIFF clip");
        held.test.core.shutdown();
    }

    /// A dictation killed after its save, before its clip was moved: the
    /// row points at a clip that is not there.
    fn dictation_with_a_missing_clip() -> (Held, String) {
        let held = dictate_as(
            "Turn left at the light.",
            Duration::ZERO,
            true,
            false,
            false,
            Some(KillAt::AfterSave),
        );
        settle(&held);
        let backend = held.test.core.backend();
        let id = backend.last_transcript().unwrap().expect("saved").id;
        assert!(!clip_path(backend.dirs(), &id).exists());
        backend.set_started(std::time::SystemTime::now() + Duration::from_secs(60 * 60));
        (held, id)
    }

    fn audio_path_of(held: &Held, id: &str) -> Option<String> {
        held.test
            .core
            .backend()
            .db()
            .unwrap()
            .get_transcript_by_id(id)
            .unwrap()
            .unwrap()
            .audio_path
    }

    /// The repair checks the clip files with the database free (a dictation
    /// can read its settings meanwhile), and takes it again only to forget
    /// the clip that is missing.
    #[test]
    fn the_repair_checks_the_files_with_the_database_free() {
        let (held, id) = dictation_with_a_missing_clip();
        let backend = held.test.core.backend();
        let mut checks = 0;
        forget_clips_never_moved_by(backend, |clip| {
            assert!(backend.db_is_free(), "the database is held during a check");
            checks += 1;
            clip.try_exists()
        });
        assert_eq!(checks, 1);
        assert_eq!(audio_path_of(&held, &id), None);
        held.test.core.shutdown();
    }

    /// A clips folder that is not there (a data drive unplugged) or can't
    /// be read: nothing is checked and no reference is cleared, since every
    /// clip would look missing.
    #[test]
    fn the_repair_skips_a_clips_folder_it_cannot_reach() {
        for unreadable in [false, true] {
            let (held, id) = dictation_with_a_missing_clip();
            let backend = held.test.core.backend();
            let clips = backend.dirs().clips();
            fs::remove_dir(&clips).unwrap();
            if unreadable {
                // A file where the folder should be: read_dir fails, and
                // not with "not found".
                fs::write(&clips, b"").unwrap();
            }
            let missing = audio_path_of(&held, &id).expect("points at its clip");
            let mut checks = 0;
            forget_clips_never_moved_by(backend, |clip| {
                checks += 1;
                clip.try_exists()
            });
            assert_eq!(checks, 0, "unreadable {unreadable}");
            assert_eq!(audio_path_of(&held, &id), Some(missing));
            held.test.core.shutdown();
        }
    }

    /// A dictation that panics after handing its check over never decided
    /// what happens to the recording: the reaper keeps the WAV.
    #[test]
    fn a_dictation_that_panics_keeps_its_wav() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("recording.wav");
        fs::write(&wav, b"RIFF").unwrap();
        let late = Arc::new(crate::voice::LateChecks::default());
        let (release, released) = channel::<()>();
        let detector = thread::spawn(move || {
            let _ = released.recv();
            Verdict::NoVoiceHeard
        });
        let check = RunningCheck {
            handle: detector,
            cancel: Arc::default(),
            unused: Arc::default(),
            late: late.clone(),
        };
        let path = wav.clone();
        let dictation = thread::spawn(move || {
            let cleanup = WavCleanup::new(path);
            cleanup.after_late_check(LateCheck {
                check,
                session_id: "session-panic".to_string(),
            });
            panic!("the dictation failed halfway");
        });
        assert!(dictation.join().is_err());
        release.send(()).unwrap();
        // Waits for the reaper, which has nothing left to stop.
        late.stop_all();
        assert!(
            wav.exists(),
            "the reaper kept the WAV of a panicked dictation"
        );
    }

    /// Shutdown stops a detector still running after its dictation went
    /// out (its tool killed, so it never outlives Scribe) and removes the
    /// temp WAV it held, instead of leaving both behind.
    #[test]
    fn shutdown_stops_a_late_check_and_removes_its_temp_wav() {
        let mut held = dictate("Turn left at the light.", Duration::ZERO, false, true);
        output_at_once(&held);
        let late = held.test.core.dictation_worker().late_checks().clone();
        assert_eq!(late.len(), 1, "the check is still running");
        // Never released: shutdown must stop it.
        drop(held.open.take());
        let started = Instant::now();
        held.test.core.shutdown();
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "shutdown stopped it"
        );
        assert!(late.is_empty());
        assert_eq!(
            held.answered.recv_timeout(Duration::from_secs(1)).unwrap(),
            Verdict::Unchecked,
            "a stopped detector counts as not run"
        );
        assert!(!held.wav.exists(), "its temp WAV was removed");
    }

    /// Closing for an update's setup stops a detector still running after
    /// its dictation went out, so none runs from Scribe's folder while the
    /// setup replaces it.
    #[test]
    fn closing_for_an_update_stops_a_late_check() {
        let held = dictate("Turn left at the light.", Duration::ZERO, false, false);
        output_at_once(&held);
        let worker = held.test.core.dictation_worker();
        assert_eq!(worker.late_checks().len(), 1, "the check is still running");
        assert!(worker.close_for_update());
        assert!(worker.late_checks().is_empty());
        assert_eq!(
            held.answered.recv_timeout(Duration::from_secs(1)).unwrap(),
            Verdict::Unchecked
        );
        worker.reopen();
        held.test.core.shutdown();
    }

    /// The test's host, up to the moment a text goes out: what the output says
    /// first is heard, and nothing reaches this machine's clipboard or keys.
    struct NoTextOut(Arc<RecordingHost>);

    impl Host for NoTextOut {
        fn emit(&self, event: CoreEvent) {
            let goes_out = matches!(event, CoreEvent::OutputStarted(_));
            self.0.emit(event);
            assert!(!goes_out, "stopped before the paste (test)");
        }

        fn paths(&self) -> &crate::paths::Paths {
            self.0.paths()
        }

        fn flavor(&self) -> crate::host::Flavor {
            self.0.flavor()
        }

        fn update_tray_status(&self, status: AppStatus) {
            self.0.update_tray_status(status);
        }

        fn update_engine_summary(&self, summary: String) {
            self.0.update_engine_summary(summary);
        }

        fn sync_settings(&self, settings: &AppSettings) {
            self.0.sync_settings(settings);
        }

        fn open_dashboard(&self, route: Option<&str>) -> Result<(), CommandError> {
            self.0.open_dashboard(route)
        }

        fn toggle_dashboard(&self) -> Result<(), CommandError> {
            self.0.toggle_dashboard()
        }

        fn main_window_logical_size(&self) -> Option<(u32, u32)> {
            self.0.main_window_logical_size()
        }

        fn app_version(&self) -> String {
            self.0.app_version()
        }

        fn exit(&self, code: i32) {
            self.0.exit(code);
        }

        fn open_path(&self, path: &Path) -> Result<(), String> {
            self.0.open_path(path)
        }

        fn show_file(&self, path: &Path) -> Result<(), String> {
            self.0.show_file(path)
        }

        fn open_url(&self, url: &str) -> Result<(), String> {
            self.0.open_url(url)
        }

        fn notify(&self, title: &str, body: &str) -> Result<(), String> {
            self.0.notify(title, body)
        }

        fn register_shortcut(&self, shortcut: HotKey) -> Result<(), String> {
            self.0.register_shortcut(shortcut)
        }

        fn unregister_shortcut(&self, shortcut: HotKey) -> Result<(), String> {
            self.0.unregister_shortcut(shortcut)
        }

        fn is_shortcut_registered(&self, shortcut: HotKey) -> bool {
            self.0.is_shortcut_registered(shortcut)
        }

        fn launch_at_login(&self) -> Result<bool, String> {
            self.0.launch_at_login()
        }

        fn set_launch_at_login(&self, enabled: bool) -> Result<(), String> {
            self.0.set_launch_at_login(enabled)
        }
    }

    /// The choice made with Shift reaches the output, with the recording when
    /// it is kept. Without one, and where files can't be pasted, the output
    /// says why it sends the text instead.
    #[test]
    fn the_output_gets_the_voice_only_when_shift_chose_it() {
        let cases: [(bool, bool, &[&str]); 4] = [
            (false, false, &["text"]),
            (false, true, &["text"]),
            (true, false, &["no recording", "text"]),
            (true, true, &["recording not pasted", "text"]),
        ];
        for (voice, kept, expected) in cases {
            // Windows would start to paste the file.
            if voice && kept && cfg!(windows) {
                continue;
            }
            let (test, recording) =
                recorded("Turn left at the light.", kept, false, |settings, _| {
                    settings.output_mode = OutputMode::AutoPaste;
                });
            let core = &test.core;
            let state = core.backend();
            *state.test_voice_detector.lock().unwrap() = Some(Ok(Duration::from_secs(1)));
            test.host.turn_voice(true);
            let mut keys = send_voice::Keys::default();
            if voice {
                keys.press(0xA0);
            }
            *state.send_voice().test_keys.lock().unwrap() = Some(keys);
            send_voice::asked(core, Intent::StartHold);
            send_voice::began(core, &recording.session_id, false);
            send_voice::ended(core, &recording.session_id);

            let parts = CoreParts {
                backend: state.clone(),
                warm_transcriber: core.warm_transcriber().clone(),
                dictation_server: None,
                note_sync: core.note_sync().clone(),
                dictation_worker: core.dictation_worker().clone(),
                hotkey_runtime: core.hotkey_runtime().clone(),
                replacements: core.replacements().clone(),
            };
            let stops = Core::new(Arc::new(NoTextOut(test.host.clone())), parts);
            let dictation = thread::spawn(move || transcribe_recording(&stops, recording));
            dictation.join().expect_err("stopped before the paste");

            let events = test.host.events();
            let said = events.iter().filter_map(|event| match event {
                CoreEvent::VoiceSend(VoiceSendEvent::TextInstead { why, .. }) => Some(match why {
                    NoVoice::NotKept => "no recording",
                    _ => "recording not pasted",
                }),
                CoreEvent::OutputStarted(_) => Some("text"),
                _ => None,
            });
            let said: Vec<_> = said.collect();
            assert_eq!(said, expected, "voice {voice}, kept {kept}");
            test.core.shutdown();
        }
    }
}
