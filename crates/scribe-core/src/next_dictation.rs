//! Starting the next dictation while the last one is still being finished.
//!
//! After a stop Scribe keeps the microphone open for the last word, then
//! transcribes and pastes, and the dictation worker does all of that in one
//! job. A key press meanwhile used to do nothing, so the words said after it
//! were never recorded, and the press meant to stop them started a recording
//! instead.
//!
//! Now such a press opens the microphone at once, on a thread of its own
//! ([`begin`]), and queues [`DictationCommand::StartNext`]. The recording
//! runs beside the job. When the job is done, the worker takes the recording
//! over ([`take_over`]): from then on it is an ordinary dictation. When the
//! person already stopped it, it ended at that press, and is transcribed and
//! pasted then. So texts always arrive in the order they were said, and the
//! app state, which knows one dictation at a time, never goes backward.
//!
//! What the two recordings share is split at the press: the last word's
//! grace of the first ends the moment the second one's microphone is open
//! ([`NextDictation::grace`]), so no audio is lost between them and none is
//! in both.
//!
//! One dictation can wait this way. Another press on top of that, or a
//! Transform Selection (which needs the selection of the app in front, and
//! the clipboard the first text is using), is answered with a notice.

use std::{
    sync::{Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use crate::{
    app_state::{AppEvent, AppStatus},
    audio::{self, StartRecordingRequest, STOP_GRACE},
    core::Core,
    dictation_state::Parts,
    dictation_worker::{DictationCommand, Intent},
    error::CommandError,
    sounds::{self, Cue},
};

/// The longest a stop's grace waits for the next recording's microphone to
/// open, from the stop.
const OPENING_LIMIT: Duration = Duration::from_millis(1_500);

/// The longest a finished text waits for a held key to come up
/// ([`NextDictation::wait_while_held`]).
const HELD_LIMIT: Duration = Duration::from_secs(5 * 60);

/// How often a wait looks again without being told of a change.
const LOOK_AGAIN: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    /// No dictation waits.
    #[default]
    None,
    /// Its microphone is being opened.
    Opening,
    /// It records.
    Recording,
    /// It was stopped, and waits to be transcribed.
    Stopped,
}

#[derive(Debug, Default)]
struct State {
    phase: Phase,
    /// Counts the dictations that waited, so the thread of one never acts
    /// for a later one.
    number: u64,
    /// Started by a key that is held down (hold-to-talk).
    held: bool,
    /// When the person asked to stop it.
    stop: Option<Instant>,
    /// The person discarded it.
    cancel: bool,
}

/// The dictation waiting for the one before it, if any.
#[derive(Default)]
pub struct NextDictation {
    state: Mutex<State>,
    changed: Condvar,
}

impl NextDictation {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>, limit: Duration) -> MutexGuard<'a, State> {
        self.changed
            .wait_timeout(state, limit)
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .0
    }

    fn set(&self, phase: Phase) {
        self.lock().phase = phase;
        self.changed.notify_all();
    }

    /// Keeps the recording that is stopping open for its last word: for
    /// `grace`, or until the next dictation's microphone is open, which
    /// hears everything from then on.
    pub(crate) fn grace(&self, grace: Duration) {
        let started = Instant::now();
        let mut state = self.lock();
        loop {
            let limit = match state.phase {
                Phase::None => grace,
                Phase::Opening => OPENING_LIMIT.max(grace),
                Phase::Recording | Phase::Stopped => return,
            };
            let left = limit.saturating_sub(started.elapsed());
            if left.is_zero() {
                return;
            }
            state = self.wait(state, left);
        }
    }

    /// Whether a dictation waits for the one being finished.
    pub(crate) fn waits(&self) -> bool {
        self.lock().phase != Phase::None
    }

    /// Waits while the key of a waiting hold-to-talk dictation is down.
    /// Pasting presses Ctrl+V, which first lets go of every key that is
    /// held: that would end the recording under the person's finger.
    pub(crate) fn wait_while_held(&self) {
        let started = Instant::now();
        let mut state = self.lock();
        while state.held
            && matches!(state.phase, Phase::Opening | Phase::Recording)
            && state.stop.is_none()
            && !state.cancel
            && started.elapsed() < HELD_LIMIT
        {
            state = self.wait(state, LOOK_AGAIN);
        }
    }
}

/// Takes `intent` when it is about the next dictation: a start while the
/// last one is being finished, or a stop or discard of the one that waits.
/// `finishing`: the dictation worker is at such a job. Never waits.
/// `Ok(false)` leaves the intent to the worker's own rules.
pub(crate) fn takes(
    core: &Core,
    intent: Intent,
    finishing: bool,
    requested: Instant,
) -> Result<bool, CommandError> {
    let next = core.backend().next_dictation();
    let mut state = next.lock();
    let toggles = matches!(
        intent,
        Intent::Toggle | Intent::ToggleNote | Intent::ToggleTransform
    );
    let starts = matches!(intent, Intent::StartHold | Intent::StartFromTray);
    let stoppable = matches!(state.phase, Phase::Opening | Phase::Recording)
        && state.stop.is_none()
        && !state.cancel;
    match state.phase {
        Phase::None => {
            let status = core.backend().app_state()?.status().clone();
            if !(toggles || starts) || !is_busy(&status, finishing) {
                return Ok(false);
            }
            if intent == Intent::ToggleTransform {
                return Err(still_finishing());
            }
            // Queued first: refused while Scribe closes for an update, and
            // ahead of whatever the recording itself will ask for.
            core.dictation_worker().queue(DictationCommand::StartNext)?;
            let number = state.number + 1;
            *state = State {
                phase: Phase::Opening,
                number,
                held: intent == Intent::StartHold,
                ..State::default()
            };
            drop(state);
            if let Err(error) = begin(core, intent, requested, number) {
                next.set(Phase::None);
                return Err(error);
            }
            Ok(true)
        }
        _ if stoppable && (toggles || intent == Intent::Stop) => {
            state.stop = Some(requested);
            next.changed.notify_all();
            Ok(true)
        }
        _ if stoppable && intent == Intent::Cancel => {
            state.cancel = true;
            next.changed.notify_all();
            Ok(true)
        }
        // Already recording.
        _ if stoppable && starts => Ok(true),
        // A third dictation.
        _ if toggles || starts => Err(still_finishing()),
        // The release of the key that pressed it, or a late discard.
        _ => Ok(matches!(intent, Intent::Stop | Intent::Cancel)),
    }
}

/// Whether the last dictation is still being finished. Its text is pasted
/// and saved while the status already reads Ready.
fn is_busy(status: &AppStatus, finishing: bool) -> bool {
    match status {
        AppStatus::Stopping | AppStatus::Transcribing | AppStatus::Pasting => true,
        AppStatus::Idle | AppStatus::Ready | AppStatus::Error => finishing,
        AppStatus::Recording | AppStatus::Paused => false,
    }
}

fn still_finishing() -> CommandError {
    CommandError::new(
        "still_finishing",
        "Scribe is still finishing your last dictation. Try again in a moment.",
    )
}

/// Opens the microphone on a thread of its own, which then ends the
/// recording when asked to while it waits.
fn begin(core: &Core, intent: Intent, requested: Instant, number: u64) -> Result<(), CommandError> {
    let core = core.clone();
    std::thread::Builder::new()
        .name("scribe-next-dictation".to_string())
        .spawn(move || run(&core, intent, requested, number))
        .map(drop)
        .map_err(|error| {
            CommandError::new(
                "recording_failed",
                format!("Could not start the next recording. {error}"),
            )
        })
}

fn run(core: &Core, intent: Intent, requested: Instant, number: u64) {
    let next = core.backend().next_dictation();
    let request = StartRecordingRequest {
        is_note: intent == Intent::ToggleNote,
        ..Default::default()
    };
    let session =
        match audio::start_next_recording(core, request, intent != Intent::StartHold, requested) {
            Ok(session) => session,
            Err(error) => {
                next.set(Phase::None);
                // An off microphone was already announced.
                if crate::mic_check::MicOff::from_code(&error.code).is_none() {
                    audio::emit_recording_error(core.host().as_ref(), error);
                }
                return;
            }
        };
    log::info!("Session {session} records while the last dictation is being finished");
    next.set(Phase::Recording);
    if intent != Intent::ToggleNote {
        crate::send_voice::began_unseen(core, &session);
    }

    // Until the worker takes it over, or the person ends it.
    let mut state = next.lock();
    let waits = |state: &State| state.phase == Phase::Recording && state.number == number;
    while waits(&state) && state.stop.is_none() && !state.cancel {
        state = next.wait(state, LOOK_AGAIN);
    }
    if !waits(&state) {
        return;
    }
    if state.cancel {
        drop(state);
        audio::cancel_next_recording(core, &session);
        next.set(Phase::None);
        return;
    }
    let stop = state.stop.unwrap_or_else(Instant::now);
    drop(state);
    // The app in front now is where its text goes.
    audio::stop_next_recording(core, &session, stop);
    next.set(Phase::Stopped);
    std::thread::sleep((stop + STOP_GRACE).saturating_duration_since(Instant::now()));
    audio::end_next_capture(core, &session);
}

/// What the worker does with the dictation that waited.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum TakenOver {
    /// Nothing waits: it was discarded, or its microphone did not open.
    Nothing,
    /// It records; the app state says so.
    Recording,
    /// It was stopped at this moment: to be transcribed now.
    Stopped(Instant),
}

/// The job before it is done: makes the waiting dictation the current one.
pub(crate) fn take_over(core: &Core) -> Result<TakenOver, CommandError> {
    let next = core.backend().next_dictation();
    let mut state = next.lock();
    // Its thread is opening the microphone, or ending the recording.
    while state.phase == Phase::Opening
        || (state.phase == Phase::Recording && (state.stop.is_some() || state.cancel))
    {
        state = next.wait(state, LOOK_AGAIN);
    }
    let taken = match state.phase {
        Phase::Stopped => TakenOver::Stopped(state.stop.unwrap_or_else(Instant::now)),
        Phase::Recording => TakenOver::Recording,
        Phase::None | Phase::Opening => return Ok(TakenOver::Nothing),
    };
    // With the lock held, so a press finds either the waiting dictation or
    // the app state Recording, never neither. The windows are told after.
    let backend = core.backend();
    let begun = (|| {
        let mut snapshots = Vec::new();
        if backend.app_state()?.snapshot().status == AppStatus::Error {
            snapshots.push(backend.transition_app_state(AppEvent::ResetError)?);
        }
        backend.set_paste_target(None);
        let recording = backend.transition_app_state(AppEvent::StartRecording)?;
        Ok((snapshots, recording))
    })();
    *state = State {
        number: state.number,
        ..State::default()
    };
    drop(state);
    next.changed.notify_all();
    match begun {
        Ok((before, recording)) => {
            let parts = Parts::of(core);
            for snapshot in &before {
                parts.publish(snapshot);
            }
            audio::announce_next_recording(core)?;
            crate::send_voice::shows(core);
            // One that already stopped goes straight on to Stopping.
            if taken == TakenOver::Recording {
                parts.publish(&recording);
            }
            Ok(taken)
        }
        Err(error) => {
            // Never leave a microphone open that no key can stop.
            let _ = audio::cancel_recording(core);
            Err(error)
        }
    }
}

/// Tells the person that a press did nothing, and why.
pub(crate) fn refuse(core: &Core, error: CommandError) {
    if error.code == "still_finishing" {
        sounds::play(core.backend(), Cue::Error);
    }
    audio::emit_recording_error(core.host().as_ref(), error);
}
