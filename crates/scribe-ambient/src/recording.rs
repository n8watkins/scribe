//! Records a PC call: both sides of it, after a yes to exactly that question.
//! The design is in docs/CALLS.md, and `questions.rs` has the rules for what
//! starts and ends one. Here the sound is opened and closed.
//!
//! **The order.** `questions` says yes, and from then on the room can't be
//! opened. The call is written down, and only when that worked is anything of
//! it opened. At the end both sides are closed first, then the end is put in
//! line behind everything they told, and only then may the room open again.
//!
//! **The sound follows.** Whatever ends a call or gets in its way tells
//! `questions`, at once, and then calls [`Engine::follow_call`]. That closes
//! both sides before it returns; [`Engine::work`] calls it as well, for what
//! nobody waits for.
//!
//! **A side that breaks** leaves the other one alone. One whose thread died
//! stays silent for the rest of the call. One that does not answer when the
//! call ends keeps the room closed until it does: its microphone may be open.

use std::{
    io,
    sync::{atomic::Ordering, Arc, Mutex},
    thread,
    time::Duration,
};

use crossbeam_channel::Sender;
use scribe_ambient_audio::{
    call_sound::{CallSound, Captures},
    Agreed, Event, Input, InputError, Listener, Now, Reason, Scorer, ServiceError, Side, Sides,
    Space, State as Hearing, Time, Track, WINDOW,
};
use scribe_ambient_store::{CallEnd, NewCall, Uuid};

use crate::{
    app::{CallApp, OnCaptures},
    core::{moment, utc, FromCall, OfCall},
    ears::{Ears, OnEvent},
    engine::{lock, log_error, still_open, Engine, Error},
    questions::{QuestionId, LET_GO},
};

/// How often the app and both threads are asked whether all is well.
const CHECK: Duration = Duration::from_secs(1);
/// After so long without any sound from the call app, the wrong thing is
/// probably being captured.
const SILENT: Duration = Duration::from_secs(60);
/// Below this it is no sound at all, only what is left of the arithmetic.
/// Somebody who says nothing is far louder.
const NO_SOUND: f32 = 1e-6;

/// The call that is being recorded, for the page and the tray: as long as
/// there is one, they have to show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedCall {
    pub id: Uuid,
    /// The call app as the user knows it.
    pub app: String,
    /// The moment of the yes.
    pub since: Time,
    /// What Them really is. `None` until its sound was opened once.
    pub captures: Option<Captures>,
    /// The microphone.
    pub me: Heard,
    /// The call app. [`Reason::NoMicrophone`] means here that its sound can't
    /// be captured.
    pub them: Heard,
    /// The call app has played no sound at all for a minute, not even
    /// silence with a little noise in it: warn.
    pub them_is_silent: bool,
    /// The call app has let go of the microphone. Offer "Still on the call"
    /// ([`Engine::still_on_the_call`]).
    pub let_go: Option<LetGo>,
    /// What was heard can't be written to the database just now. The sound
    /// itself is saved.
    pub not_saved: bool,
}

/// Whether one side of a call is heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heard {
    /// It is being opened, or nothing has come from it yet.
    Starting,
    Yes,
    /// [`Reason::Away`]: another app opened the microphone, and nobody has
    /// said yet that everyone on that call agrees too.
    No {
        reason: Reason,
        since: Time,
    },
    /// Its thread died or does not answer. The other side goes on.
    Broken(ServiceError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LetGo {
    pub since: Time,
    /// Then the call was over at `since`, and what came after is erased.
    pub ends: Time,
}

/// Both sides at work. It is behind a lock of its own, `call`.
pub(crate) struct Recorder {
    uuid: Uuid,
    /// Me and Them. `None` once its thread died.
    sides: [Option<Box<dyn Ears>>; 2],
    /// They were told to open, and not to close since.
    open: bool,
    /// The call ended, and a side has not said yet that it is closed.
    over: bool,
    check_due: Duration,
}

type Done = Result<(), ServiceError>;

impl Recorder {
    /// Both at once: one that hangs takes ten seconds to give up on, and the
    /// other must not stay open for that long.
    fn both(&mut self, what: impl Fn(Track, &dyn Ears) -> Done + Sync) -> [Option<Done>; 2] {
        let [me, them] = &mut self.sides;
        let run = |track, side: &mut Option<Box<dyn Ears>>| {
            let ears = side.as_mut()?;
            Some(what(track, &**ears))
        };
        let run = &run;
        thread::scope(|scope| {
            let them = scope.spawn(move || run(Track::Them, them));
            let me = run(Track::Me, me);
            [me, them.join().unwrap_or(Some(Err(ServiceError::Gone)))]
        })
    }
}

/// What [`RecordedCall`] is made from, told by the listening threads.
pub(crate) struct ShownCall {
    uuid: Option<Uuid>,
    captures: Option<Captures>,
    hearing: [Hearing; 2],
    broken: [Option<ServiceError>; 2],
    /// Since when Them is open without any sound.
    silent_since: Option<Duration>,
    space: Space,
}

impl Default for ShownCall {
    fn default() -> Self {
        Self {
            uuid: None,
            captures: None,
            hearing: [Hearing::Starting; 2],
            broken: [None; 2],
            silent_since: None,
            space: Space::Enough,
        }
    }
}

impl ShownCall {
    fn heard(&self, track: Track) -> Heard {
        let side = track as usize;
        match (self.broken[side], self.hearing[side]) {
            (Some(error), _) => Heard::Broken(error),
            (_, Hearing::Listening) => Heard::Yes,
            // Not opened yet.
            (_, Hearing::Starting)
            | (
                _,
                Hearing::NotHearing {
                    reason: Reason::Off,
                    ..
                },
            ) => Heard::Starting,
            (_, Hearing::NotHearing { reason, since }) => Heard::No { reason, since },
        }
    }

    fn hears(&mut self, track: Track, state: Hearing, now: Duration) {
        self.hearing[track as usize] = state;
        if track == Track::Them {
            match state {
                Hearing::NotHearing { .. } => self.silent_since = None,
                _ => {
                    self.silent_since.get_or_insert(now);
                }
            }
        }
    }
}

/// Them's voice detector, which also notices whether there is any sound.
struct Listens {
    detector: Box<dyn Scorer>,
    shown: Arc<Mutex<ShownCall>>,
    clock: Arc<dyn scribe_ambient_audio::Clock>,
}

impl Scorer for Listens {
    fn score(&mut self, window: &[f32; WINDOW]) -> f32 {
        if window.iter().any(|sample| sample.abs() > NO_SOUND) {
            let now = self.clock.now().steady;
            lock(&self.shown).silent_since = Some(now);
        }
        self.detector.score(window)
    }

    fn reset(&mut self) {
        self.detector.reset();
    }
}

impl Engine {
    // ---- What a page and the tray use ----

    /// The call that is recorded now. It waits for nothing, so the window's
    /// thread may ask. Only this says that one is: a row in the database
    /// without an end does not.
    pub fn recording(&self) -> Option<RecordedCall> {
        let recording = lock(&self.questions).recording()?;
        let not_saved = lock(&self.shown).not_saved;
        let now = self.parts.clock.now().steady;
        let shown = lock(&self.shown_call);
        let nothing_yet = ShownCall::default();
        let shown = match shown.uuid == Some(recording.uuid) {
            true => &*shown,
            false => &nothing_yet,
        };
        let silent = |since| now.saturating_sub(since) >= SILENT;
        Some(RecordedCall {
            id: recording.uuid,
            app: recording.app,
            since: recording.since,
            captures: shown.captures,
            me: shown.heard(Track::Me),
            them: shown.heard(Track::Them),
            them_is_silent: shown.silent_since.is_some_and(silent),
            let_go: recording.let_go.map(|since| LetGo {
                since,
                ends: Time(since.0 + LET_GO.as_micros() as i64),
            }),
            not_saved,
        })
    }

    /// "Stop". Both sides are closed when this returns, and the rest of the
    /// call is not heard by listening either, as after "Pause for this call".
    /// `false` when this one was not recorded any more.
    pub fn stop_recording(&self, call: Uuid) -> Result<bool, Error> {
        let now = self.parts.clock.now();
        let stopped = lock(&self.questions).stop_recording(call, now);
        // Also when something else ended it a moment ago.
        self.follow_call()?;
        self.tell();
        Ok(stopped)
    }

    /// The same for the key, which knows no call. Whether one was recorded.
    pub(crate) fn stop_any_recording(&self) -> Result<bool, Error> {
        let recorded = lock(&self.questions).recording();
        match recorded {
            Some(call) => self.stop_recording(call.uuid),
            None => Ok(false),
        }
    }

    /// [`crate::App::records_calls`] says something else now. Turned off, no
    /// call is asked about to be recorded, and the one that is recorded ends
    /// here. Turned on, the calls that go on are asked about.
    pub fn records_calls_changed(&self) -> Result<(), Error> {
        self.look_whether_it_records();
        self.close_for_question()
    }

    fn look_whether_it_records(&self) -> bool {
        let records = self.parts.app.records_calls();
        let now = self.parts.clock.now().time;
        lock(&self.questions).set_records(records, now);
        records
    }

    /// "Still on the call", though its app let go of the microphone. It holds
    /// until the app takes it again and lets go once more. `false` when it was
    /// too late or there was nothing to say.
    pub fn still_on_the_call(&self, call: Uuid) -> bool {
        let now = self.parts.clock.now();
        lock(&self.questions).still_on_the_call(call, now)
    }

    // ---- Starting ----

    /// "Record this call", as the answer to that question. `false` when it
    /// starts nothing.
    pub(crate) fn record(&self, question: QuestionId) -> Result<bool, Error> {
        if !self.look_whether_it_records() {
            return Ok(false);
        }
        let now = self.parts.clock.now();
        let uuid = Uuid::new_v4();
        {
            let mut call = lock(&self.call);
            if call.is_some() || self.stop.closing.load(Ordering::SeqCst) {
                return Ok(false);
            }
            let Some((app, name)) = lock(&self.questions).record(question, uuid, now) else {
                return Ok(false);
            };
            let new = NewCall {
                uuid,
                app_key: &app,
                app_name: &name,
                agreed_at: utc(now.time),
                started_at: moment(now.time, self.parts.clock.local_offset(now.time)),
            };
            if let Err(error) = self.with_core(|core| core.begin_call(&new)) {
                lock(&self.questions).is_not_recorded();
                return Err(error.into());
            }
            match self.hire_both(uuid, now, app) {
                Ok(recorder) => *call = Some(recorder),
                Err(error) => {
                    lock(&self.questions).is_not_recorded();
                    self.tell_end(uuid, now.time, CallEnd::Problem);
                    drop(call);
                    self.with_core(|_| ());
                    return Err(Error::Listening(error));
                }
            }
        }
        // One that does not open is shown as broken, and the other goes on.
        log_error("A call can't be recorded as it should", self.follow_call());
        self.with_core(|_| ());
        self.tell();
        Ok(true)
    }

    /// Puts both sides to work, with nothing opened yet.
    fn hire_both(&self, uuid: Uuid, now: Now, app: String) -> io::Result<Recorder> {
        *lock(&self.shown_call) = ShownCall {
            uuid: Some(uuid),
            ..ShownCall::default()
        };
        let parts = &self.parts;
        let me = Side {
            input: parts.app.microphone(),
            scorer: parts.app.voice_detector(),
        };
        let them = Side {
            input: self.call_sound(uuid, app),
            scorer: Box::new(Listens {
                detector: parts.app.voice_detector(),
                shown: Arc::clone(&self.shown_call),
                clock: Arc::clone(&parts.clock),
            }),
        };
        let agreed = Agreed::everyone(now.time);
        let sides = [me, them];
        let sides = Sides::new(
            agreed,
            &parts.folder,
            uuid,
            sides,
            &parts.rules,
            &parts.disk,
            &parts.clock,
        );
        let mut recorder = Recorder {
            uuid,
            sides: [
                Some(self.hire_side(uuid, Track::Me, sides.me)?),
                Some(self.hire_side(uuid, Track::Them, sides.them)?),
            ],
            open: false,
            over: false,
            check_due: now.steady + CHECK,
        };
        if !lock(&self.questions).may_record() {
            // Another app has the microphone too: a gap from the beginning.
            let done = recorder.both(|_, ears| ears.stop(Reason::Away));
            self.note(&mut recorder, done);
        }
        Ok(recorder)
    }

    fn call_sound(&self, uuid: Uuid, app: String) -> Box<dyn Input> {
        let told = || -> OnCaptures {
            let (shown, events) = (Arc::clone(&self.shown_call), self.from_calls.clone());
            Box::new(move |captures| {
                lock(&shown).captures = Some(captures);
                put(&events, uuid, OfCall::Captures(captures));
            })
        };
        let scribe = Arc::clone(&self.parts.app);
        if let Some(input) = scribe.call_sound(&app, told()) {
            return input;
        }
        let process = move || match scribe.call_app(&app) {
            CallApp::Running(process) => Ok(process),
            CallApp::Closed => Err(InputError("the call app has closed".to_string())),
            CallApp::Unknown => Err(InputError("the call app can't be found".to_string())),
        };
        Box::new(CallSound::new(process, told()))
    }

    fn hire_side(&self, uuid: Uuid, track: Track, side: Listener) -> io::Result<Box<dyn Ears>> {
        let events = self.from_calls.clone();
        let shown = Arc::clone(&self.shown_call);
        let questions = Arc::clone(&self.questions);
        let clock = Arc::clone(&self.parts.clock);
        let on_event: OnEvent = Box::new(move |event| {
            match &event {
                Event::State(state) => {
                    let now = clock.now().steady;
                    lock(&shown).hears(track, *state, now);
                    if let Hearing::NotHearing {
                        reason: Reason::DiskFull,
                        since,
                    } = state
                    {
                        let mut questions = lock(&questions);
                        questions.end_this_recording(uuid, *since, CallEnd::DiskFull);
                    }
                }
                Event::Space(space) => lock(&shown).space = *space,
                _ => {}
            }
            put(&events, uuid, OfCall::Heard(track, event));
        });
        (self.hire)(side, on_event)
    }

    // ---- Following what `questions` says ----

    /// Opens or closes both sides as `questions` says now, and ends the call
    /// if it is over. What had to be closed is closed when this returns, or
    /// it is [`Error::StillOpen`], for as long as that is so. Returns whether
    /// the call ended.
    ///
    /// Call it after `questions` was told, and with neither `ears` nor `core`
    /// held.
    pub(crate) fn follow_call(&self) -> Result<bool, Error> {
        let mut call = lock(&self.call);
        let Some(recorder) = call.as_mut() else {
            return Ok(false);
        };
        if recorder.over {
            // `watch_call` notices when it answers.
            return Err(Error::StillOpen);
        }
        let (end, may) = {
            let questions = lock(&self.questions);
            (questions.recording_end(), questions.may_record())
        };
        if let Some((at, by)) = end {
            let done = recorder.both(|_, ears| ears.stop(Reason::Off));
            (recorder.open, recorder.over) = (false, true);
            let stuck = self.note(recorder, done);
            self.tell_end(recorder.uuid, at, by);
            let now = self.parts.clock.now();
            lock(&self.questions).recording_is_over(stuck, now);
            if !stuck {
                *call = None;
            }
            drop(call);
            self.with_core(|_| ());
            return match stuck {
                true => Err(Error::StillOpen),
                false => Ok(true),
            };
        }
        if may == recorder.open {
            return Ok(false);
        }
        recorder.open = may;
        let done = recorder.both(|_, ears| match may {
            true => ears.start(),
            false => ears.stop(Reason::Away),
        });
        match self.note(recorder, done) {
            true => Err(Error::StillOpen),
            false => Ok(false),
        }
    }

    fn tell_end(&self, uuid: Uuid, at: Time, by: CallEnd) {
        put(&self.from_calls, uuid, OfCall::End(at, by));
    }

    /// Notes which sides did not do what they were told. Whether one does not
    /// answer.
    fn note(&self, recorder: &mut Recorder, done: [Option<Done>; 2]) -> bool {
        let now = self.parts.clock.now().time;
        let mut stuck = false;
        for (track, done) in Track::BOTH.into_iter().zip(done) {
            let Some(done) = done else { continue };
            let side = track as usize;
            let before = {
                let mut shown = lock(&self.shown_call);
                std::mem::replace(&mut shown.broken[side], done.err())
            };
            if done.is_err() && before != done.err() {
                log::error!("One side of a call ({track}) is broken: {done:?}");
            }
            stuck |= done == Err(ServiceError::Stuck);
            if done == Err(ServiceError::Gone) {
                // Its microphone went with it.
                recorder.sides[side] = None;
                let state = Hearing::NotHearing {
                    reason: Reason::Lost,
                    since: now,
                };
                let event = OfCall::Heard(track, Event::State(state));
                put(&self.from_calls, recorder.uuid, event);
            }
        }
        if recorder.sides.iter().all(Option::is_none) {
            let mut questions = lock(&self.questions);
            questions.end_this_recording(recorder.uuid, now, CallEnd::Problem);
        }
        // While it is recorded the microphone is meant to be open.
        lock(&self.shown).call_is_stuck = stuck && !recorder.open;
        stuck
    }

    /// About once a second: whether the call app still runs, whether Scribe
    /// may still record, and whether both threads work.
    pub(crate) fn watch_call(&self) {
        let now = self.parts.clock.now();
        let uuid = {
            let mut call = lock(&self.call);
            let due = call.as_mut().filter(|call| now.steady >= call.check_due);
            let Some(recorder) = due else { return };
            recorder.check_due = now.steady + CHECK;
            recorder.uuid
        };
        let app = lock(&self.questions).recorded_app();
        if let Some(app) = app {
            // Asked with no lock held.
            let by = if !self.parts.app.records_calls() {
                Some(CallEnd::Stopped)
            } else {
                let closed = self.parts.app.call_app(&app) == CallApp::Closed;
                closed.then_some(CallEnd::AppClosed)
            };
            if let Some(by) = by {
                lock(&self.questions).end_this_recording(uuid, now.time, by);
            }
        }
        let mut call = lock(&self.call);
        let Some(recorder) = call.as_mut().filter(|call| call.uuid == uuid) else {
            return;
        };
        let check = |side: &Option<Box<dyn Ears>>| side.as_ref().map(|ears| ears.check());
        let [me, them] = &recorder.sides;
        let done = [check(me), check(them)];
        let stuck = self.note(recorder, done);
        if recorder.over && !stuck {
            *call = None;
            lock(&self.questions).call_is_closed(now.time);
        }
    }

    // ---- What else happens during a call ----

    /// As [`Self::cut`], for both sides.
    pub(crate) fn cut_call(&self) {
        let mut call = lock(&self.call);
        if let Some(recorder) = call.as_mut().filter(|recorder| recorder.open) {
            let broken = lock(&self.shown_call).broken;
            let done = recorder.both(|track, ears| match broken[track as usize] {
                // It would hold up the dictation.
                Some(error) => Err(error),
                None => ears.cut(),
            });
            self.note(recorder, done);
        }
    }

    /// The PC sleeps, or woke.
    pub(crate) fn call_sleeps(&self, sleeps: bool) -> Result<(), Error> {
        let mut call = lock(&self.call);
        let Some(recorder) = call.as_mut().filter(|recorder| !recorder.over) else {
            return Ok(());
        };
        let done = recorder.both(|_, ears| match sleeps {
            true => ears.sleep(),
            false => ears.wake(),
        });
        match self.note(recorder, done) && sleeps {
            true => Err(Error::StillOpen),
            false => Ok(()),
        }
    }

    /// Me goes on with the microphone that is right by now. Them does not
    /// depend on a device, or looks after it by itself.
    pub(crate) fn call_microphone_changed(&self) -> Result<(), Error> {
        let mut call = lock(&self.call);
        let Some(recorder) = call.as_mut().filter(|recorder| recorder.open) else {
            return Ok(());
        };
        let Some(me) = &recorder.sides[Track::Me as usize] else {
            return Ok(());
        };
        let mut done = me.stop(Reason::NoMicrophone);
        // If not, `follow_call` closes the other side too.
        if done.is_ok() && lock(&self.questions).may_record() {
            done = me.start();
        }
        self.note(recorder, [Some(done), None]);
        still_open(done)
    }

    /// Scribe closes, and `closing` says so already.
    pub(crate) fn close_call(&self) {
        // One that is just starting has started when this lock is free, and
        // none starts after it.
        drop(lock(&self.call));
        let now = self.parts.clock.now().time;
        lock(&self.questions).end_recording(now, CallEnd::Quit);
        log_error("A call can't be ended as it should", self.follow_call());
        *lock(&self.call) = None;
    }

    /// The room on the drive that a call sees.
    pub(crate) fn space_of_call(&self) -> Option<Space> {
        let recording = lock(&self.questions).recording()?;
        let shown = lock(&self.shown_call);
        (shown.uuid == Some(recording.uuid)).then_some(shown.space)
    }
}

fn put(events: &Sender<FromCall>, call: Uuid, what: OfCall) {
    let _ = events.send(FromCall { call, what });
}
