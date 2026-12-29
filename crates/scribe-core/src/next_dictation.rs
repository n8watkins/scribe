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
//! grace of the first ends once it holds everything up to where the second
//! one begins ([`NextDictation::grace`]). Not when the second one's
//! microphone is open: a stream delivers nothing for a while after its
//! start returned, and closing one loses what it had not delivered yet. So
//! no audio is lost between them, and only a few buffers are in both.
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
    audio::{self, Heard, StartRecordingRequest, STOP_GRACE},
    core::Core,
    dictation_state::Parts,
    dictation_worker::{DictationCommand, Intent},
    error::CommandError,
    hotkey_uses::{self, HotkeyUse},
    sounds::{self, Cue},
};

/// The longest a stop's grace waits for the next recording's microphone to
/// open, from the stop. As long as a disk may stop answering without failing
/// a recording (`recording_file::DISK_STALL_LIMIT`), which holds up opening
/// the microphone too: the first recording has the words meanwhile, and they
/// are in no other.
const OPENING_LIMIT: Duration = Duration::from_secs(5);

/// How far past the next recording's first sample the one before it must
/// reach: the times come from the audio device, and each may be off by
/// about a buffer.
const HANDOVER_MARGIN: Duration = Duration::from_millis(20);

/// How much longer than [`STOP_GRACE`] a stop waits for audio that is still
/// on its way: a Bluetooth headset sends it a fraction of a second late, and
/// a busy PC hands it over late. Also how long a grace waits for the next
/// recording once its microphone is open, and once its audio arrives: one
/// that went quiet for good holds up a finished text no longer than this.
const LATE_AUDIO: Duration = Duration::from_millis(500);

/// How often a grace looks how far its recording reaches by now.
const LOOK_AT_AUDIO: Duration = Duration::from_millis(5);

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
    /// The hotkey that discarded it, to be counted.
    cancelled_by: Option<HotkeyUse>,
    /// What its recording has heard so far.
    heard: Heard,
}

impl State {
    /// It is on its way or records, and nobody ended it yet.
    fn stoppable(&self) -> bool {
        matches!(self.phase, Phase::Opening | Phase::Recording)
            && self.stop.is_none()
            && !self.cancel
    }
}

/// The dictation waiting for the one before it, if any.
#[derive(Default)]
pub struct NextDictation {
    state: Mutex<State>,
    changed: Condvar,
    /// Tests: the time everything here goes by.
    #[cfg(test)]
    pub(crate) test_clock: Mutex<Option<std::sync::Arc<crate::test_room::Clock>>>,
}

impl NextDictation {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The time stops and graces go by.
    pub(crate) fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(clock) = self.clock() {
            return clock.now();
        }
        Instant::now()
    }

    #[cfg(test)]
    pub(crate) fn clock(&self) -> Option<std::sync::Arc<crate::test_room::Clock>> {
        self.test_clock.lock().unwrap().clone()
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>, limit: Duration) -> MutexGuard<'a, State> {
        #[cfg(test)]
        if let Some(clock) = self.clock() {
            return clock.look_after(|| {
                let moment = Duration::from_millis(1);
                self.changed.wait_timeout(state, moment).unwrap().0
            });
        }
        self.changed
            .wait_timeout(state, limit)
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .0
    }

    fn set(&self, phase: Phase) {
        self.lock().phase = phase;
        self.changed.notify_all();
    }

    /// How long to wait before looking again whether a recording stopped at
    /// `stopped` holds its last word: everything heard until [`STOP_GRACE`]
    /// after the stop, not only what arrived by then. `None` once it does,
    /// or when that audio is not coming ([`LATE_AUDIO`], or its microphone
    /// is gone).
    fn last_word_in(&self, stopped: Instant, heard: &Heard) -> Option<Duration> {
        let ends = stopped + STOP_GRACE;
        let now = self.now();
        let heard = heard.get();
        if heard.over || heard.until.is_some_and(|until| until >= ends) {
            return None;
        }
        if now < ends {
            // Nothing wakes it when the microphone goes away.
            return Some((ends - now).min(LOOK_AGAIN));
        }
        (now < ends + LATE_AUDIO).then_some(LOOK_AT_AUDIO)
    }

    /// Keeps the recording that was stopped at `stopped` open for its last
    /// word ([`Self::last_word_in`]), or, once a next dictation is on its
    /// way, until this recording holds everything up to where that one
    /// begins. `heard` is what this one has heard so far.
    pub(crate) fn grace(&self, stopped: Instant, heard: &Heard) {
        // When the next one's microphone opened, then when its audio came.
        let (mut opened, mut arrived) = (None, None);
        let mut state = self.lock();
        loop {
            let now = self.now();
            let this = heard.get();
            let next = state.heard.get();
            // Zeros are not hearing: a Bluetooth headset sends them until it
            // is ready. Unless this microphone hears zeros too (a noise gate
            // in a pause).
            let begins = next.sound.or(next.begins.filter(|_| this.silent));
            // None waits, or it will hear nothing: it was discarded, maybe
            // while its microphone still opens, or its microphone is gone.
            let none =
                state.phase == Phase::None || state.cancel || (next.over && begins.is_none());
            let look_in = if none {
                (opened, arrived) = (None, None);
                self.last_word_in(stopped, heard)
            } else {
                let limit = if next.begins.is_some() {
                    *arrived.get_or_insert(now) + LATE_AUDIO
                } else if state.phase == Phase::Opening {
                    stopped + OPENING_LIMIT
                } else {
                    *opened.get_or_insert(now) + LATE_AUDIO
                };
                let holds_it = begins
                    .zip(this.until)
                    .is_some_and(|(begins, until)| until >= begins + HANDOVER_MARGIN);
                (!this.over && !holds_it && now < limit).then(|| (limit - now).min(LOOK_AT_AUDIO))
            };
            let Some(look_in) = look_in else {
                return;
            };
            state = self.wait(state, look_in);
        }
    }

    /// Whether a dictation waits for the one being finished.
    pub(crate) fn waits(&self) -> bool {
        self.lock().phase != Phase::None
    }

    /// Stops the dictation that waits, as a press does, when this is what it
    /// hears. `false` when it is another recording's, or it was stopped.
    pub(crate) fn stop_waiting(&self, heard: &Heard) -> bool {
        let now = self.now();
        let mut state = self.lock();
        let stops = state.stoppable() && state.heard.is(heard);
        if stops {
            state.stop = Some(now);
            self.changed.notify_all();
        }
        stops
    }

    /// Waits while the key of a waiting hold-to-talk dictation is down.
    /// Pasting presses Ctrl+V, which first lets go of every key that is
    /// held: that would end the recording under the person's finger.
    pub(crate) fn wait_while_held(&self) {
        let started = Instant::now();
        let mut state = self.lock();
        while state.held && state.stoppable() && started.elapsed() < HELD_LIMIT {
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
    hotkey: Option<HotkeyUse>,
    finishing: bool,
    requested: Instant,
) -> Result<bool, CommandError> {
    let next = core.backend().next_dictation();
    let mut state = next.lock();
    let toggles = matches!(
        intent,
        Intent::Toggle | Intent::ToggleNote | Intent::ToggleVoice | Intent::ToggleTransform
    );
    let starts = matches!(intent, Intent::StartHold | Intent::StartFromTray);
    let stoppable = state.stoppable();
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
            let heard = Heard::default();
            *state = State {
                phase: Phase::Opening,
                number,
                held: intent == Intent::StartHold,
                heard: heard.clone(),
                ..State::default()
            };
            drop(state);
            if let Err(error) = begin(core, intent, hotkey, requested, number, heard) {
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
            state.cancelled_by = hotkey;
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
fn begin(
    core: &Core,
    intent: Intent,
    hotkey: Option<HotkeyUse>,
    requested: Instant,
    number: u64,
    heard: Heard,
) -> Result<(), CommandError> {
    let core = core.clone();
    std::thread::Builder::new()
        .name("scribe-next-dictation".to_string())
        .spawn(move || run(&core, intent, hotkey, requested, number, heard))
        .map(drop)
        .map_err(|error| {
            CommandError::new(
                "recording_failed",
                format!("Could not start the next recording. {error}"),
            )
        })
}

fn run(
    core: &Core,
    intent: Intent,
    hotkey: Option<HotkeyUse>,
    requested: Instant,
    number: u64,
    heard: Heard,
) {
    let next = core.backend().next_dictation();
    #[cfg(test)]
    let _watched = next.clock().map(|clock| clock.watch("next"));
    let request = StartRecordingRequest {
        is_note: intent == Intent::ToggleNote,
        ..Default::default()
    };
    let session = match audio::start_next_recording(
        core,
        request,
        intent != Intent::StartHold,
        requested,
        &heard,
    ) {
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
    // First, because a worker that waits for the phase below takes the
    // recording over at once, and tells the pill what it sends.
    crate::send_voice::began_unseen(core, &session, intent == Intent::ToggleNote);
    next.set(Phase::Recording);
    if let Some(hotkey) = hotkey {
        hotkey_uses::count(core, hotkey);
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
        let cancelled_by = state.cancelled_by;
        drop(state);
        audio::cancel_next_recording(core, &session);
        next.set(Phase::None);
        if let Some(hotkey) = cancelled_by {
            hotkey_uses::count(core, hotkey);
        }
        return;
    }
    let stop = state.stop.unwrap_or_else(|| next.now());
    drop(state);
    // The app in front now is where its text goes.
    audio::stop_next_recording(core, &session, stop);
    next.set(Phase::Stopped);
    let mut state = next.lock();
    while state.phase == Phase::Stopped && state.number == number {
        let Some(look_in) = next.last_word_in(stop, &heard) else {
            drop(state);
            audio::end_next_capture(core, &session);
            return;
        };
        state = next.wait(state, look_in);
    }
    // Taken over meanwhile: its own stop closes the microphone, which may
    // have to wait for yet another dictation's.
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
        Phase::Stopped => TakenOver::Stopped(state.stop.unwrap_or_else(|| next.now())),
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

/// On the real clock, where only a wake-up or the end of a wait makes
/// anyone look again: the test clock (`test_room`) has everyone look all the
/// time. What a wait must not last is seconds away from what it does last, so
/// a slow machine changes nothing.
#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::core::test_core::TestCore;

    fn opening(core: &Core) {
        core.backend().next_dictation().set(Phase::Opening);
    }

    fn discard(core: &Core) {
        assert!(takes(core, Intent::Cancel, None, true, Instant::now()).unwrap());
    }

    #[test]
    fn a_discard_wakes_whoever_waits() {
        let test = TestCore::new();
        opening(&test.core);
        let (waits, waiting) = mpsc::channel();
        let core = test.core.clone();
        let waiter = std::thread::spawn(move || {
            let next = core.backend().next_dictation();
            let mut state = next.lock();
            // The discard needs the lock, which only the wait gives up.
            waits.send(()).unwrap();
            let started = Instant::now();
            while !state.cancel {
                state = next.wait(state, Duration::from_secs(60));
            }
            started.elapsed()
        });
        waiting.recv().unwrap();
        discard(&test.core);
        let took = waiter.join().unwrap();
        assert!(took < Duration::from_secs(30), "{took:?}");
    }

    #[test]
    fn a_discard_ends_the_wait_for_a_microphone_that_opens() {
        let test = TestCore::new();
        opening(&test.core);
        let stopped = Instant::now();
        let core = test.core.clone();
        let grace = std::thread::spawn(move || {
            let next = core.backend().next_dictation();
            next.grace(stopped, &Heard::default());
            stopped.elapsed()
        });
        discard(&test.core);
        let took = grace.join().unwrap();
        assert!(took >= STOP_GRACE, "{took:?}");
        assert!(took < OPENING_LIMIT, "{took:?}");
    }

    /// The microphone goes away in the grace of an ordinary stop. The stop
    /// is put a minute ahead, so its grace is a long one.
    #[test]
    fn a_microphone_that_goes_away_ends_the_grace() {
        let heard = Heard::default();
        let gone = heard.clone();
        let started = Instant::now();
        let grace = std::thread::spawn(move || {
            let stopped = started + Duration::from_secs(60);
            NextDictation::default().grace(stopped, &heard);
            started.elapsed()
        });
        std::thread::sleep(Duration::from_millis(200));
        gone.end();
        let took = grace.join().unwrap();
        assert!(took >= Duration::from_millis(200), "{took:?}");
        assert!(took < Duration::from_secs(30), "{took:?}");
    }
}
