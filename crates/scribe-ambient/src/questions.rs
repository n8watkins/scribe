//! What Scribe asks. Two questions keep the microphone closed until somebody
//! answers: is everyone here all right with it, and is everyone on this call.
//! The third is asked while it is open, and closes it when nobody answers: is
//! anybody still there. `still_there.rs` has the rules of that one.
//!
//! **One is shown at a time:** the guest check, then the calls, then whether
//! anybody is there. That one is only ever asked while no other is, and its
//! time runs on when another comes in between.
//!
//! Only what is known and decided is here. It never blocks, so the engine may
//! ask at any moment: `engine.rs` moves the microphone and `core.rs` the
//! database. Both hold this lock for a moment only, and take no other in it.
//!
//! **The guest check** waits from "Someone's here" to "Everyone said yes",
//! whatever happens in between. "Stay paused" only puts the question away; the
//! key brings it back.
//!
//! **Calls.** Every app that has the microphone open is a call until somebody
//! says that everyone on it agreed:
//! - Each app needs its own yes. Listening goes on when none is left without.
//! - It pauses at once, and asks only when the app still has the microphone
//!   after [`ASK_AFTER`]: a browser that looks whether it may, or a word said
//!   to voice typing, is no question.
//! - An app that comes back within [`SAME_CALL`] is on the same call, with the
//!   same answer: apps let go for a moment to change devices.
//! - An app that had the microphone before listening was turned on is asked
//!   about all the same, before anything is heard.
//!
//! **What was heard since an app opened the microphone** ([`Held`]) is held
//! until the question is settled. One yes for every app that is there keeps
//! it. Everything else erases it: a no, an app that left without an answer, a
//! pause, a guest, and Scribe closing or crashing.
//!
//! **A call that is recorded** ([`Questions::record`]) began with the third
//! answer to the question about it. From that yes to its end the room stays
//! closed, so nothing is held meanwhile, and what was held before the yes is
//! erased: a recording begins with the yes. Whatever ends it is noted here
//! first, at once ([`Questions::end_recording`]), and the sound follows, as it
//! does for the room. The first end counts.
//! - Another app that opens the microphone closes both sides until somebody
//!   answered for it too. That is a gap, not the end.
//! - A guest, a lock, and turning listening off are the end. After the first
//!   two the call is asked about again: that yes was for who was there.
//! - When the app has let go of the microphone and nobody said that the call
//!   goes on, it was over then, whatever ends it: only Stop and "Pause for
//!   this call" are about the call itself and count from the click.
//! - An app that somebody said no to before the yes does not hold it up: that
//!   no was known. Some keep the microphone all day.
//!
//! **With listening off** ([`Questions::set_records`] alone) a call is asked
//! about only to record it, and the other two questions never come up. A
//! guest check that was put away is about listening, so it is not in the way
//! of a call; one that is on the screen is, and "Stay paused" is then a no to
//! the calls of that moment as well. Turning listening off ends a recording,
//! being off does not: so one that began while it was off goes on.
//!
//! **Scribe's own voice** ([`Questions::prompt_begins`]) comes back through
//! the microphone, and says the very words that are the answer. So what is
//! heard while it speaks is held and erased in the same way, before any text
//! is made of it.

use std::time::Duration;

use scribe_ambient_audio::{Now, Time};
use scribe_ambient_store::{CallEnd, GuestChoice, Uuid};

use crate::still_there::{Around, Stay, StillThere};

/// An app has the microphone for this long before anybody is asked. A guess.
const ASK_AFTER: Duration = Duration::from_secs(3);
/// An app that let go of the microphone may take it again for this long. A
/// guess as well. Listening comes back after it.
const SAME_CALL: Duration = Duration::from_secs(3);
/// The app of a recorded call may let go for this long: some do that while
/// their user is muted. After it, the call was over the moment it let go.
pub(crate) const LET_GO: Duration = Duration::from_secs(3 * 60);
/// The app is known to have opened the microphone after the last look at who
/// has it, give or take this. So a wrong clock never costs a whole day.
const SINCE_LAST_LOOK: Duration = Duration::from_secs(60);
/// The erased time ends this long before Scribe's own voice does: the next
/// phrase reaches back over the cut there by 0.2 seconds, sound comes in a
/// little late (more so over Bluetooth), and it may be the answer. What was
/// said up to the cut is a phrase that goes as a whole.
const VOICE_IS_OVER: Duration = Duration::from_millis(500);
/// It takes a few seconds. One that never ended must not erase the evening.
const LONGEST_PROMPT: Duration = Duration::from_secs(30);

/// One time a question was asked. An answer names it, so that one given late
/// never answers the next question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct QuestionId(u64);

#[cfg(test)]
impl QuestionId {
    pub fn of_a_test(id: u64) -> Self {
        Self(id)
    }
}

/// What is asked now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub id: QuestionId,
    pub about: About,
    /// When "Someone's here" was pressed, the app opened the microphone, or
    /// it was asked.
    pub since: Time,
    /// For [`About::Call`]: what to offer, in this order, and nothing else.
    /// The answers to the other two are always the same, so it is empty.
    pub answers: Vec<Answer>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    /// Whether everyone in the room said yes.
    Guest,
    /// Whether everyone on the call in this app agreed.
    Call { app: String },
    /// Whether anybody is still there. The microphone is open meanwhile, and
    /// closes two minutes after [`Question::since`].
    StillThere {
        /// Saying "keep listening" is an answer too. Not after three times in
        /// a row: then the PC has to be touched.
        by_voice: bool,
    },
}

/// What can be clicked. The first two answer [`About::Guest`], the next three
/// [`About::Call`], the others [`About::StillThere`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    EveryoneSaidYes,
    StayPaused,
    /// While another call is recorded: keep recording that one. It is no
    /// answer when there is neither listening nor a recording to go on with.
    KeepListening,
    /// Also after a yes, as long as the call goes on. With listening off it
    /// is "Not this call".
    PauseForThisCall,
    /// Everyone on the call agreed that both sides of it are recorded. The
    /// only thing that ever starts a recording. It is refused until
    /// [`crate::App::records_calls`] says yes, and not among
    /// [`Question::answers`] before.
    RecordThisCall,
    /// What any key or the mouse says as well.
    StillHere,
    Stay(Stay),
}

/// Another app that has the microphone open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicrophoneUser {
    /// What tells it from other apps.
    pub app: String,
    /// What the user calls it. It may be told better later.
    pub name: String,
    pub since: Time,
}

struct Guest {
    id: QuestionId,
    since: Time,
    /// The question is on the screen. After "Stay paused" it is not.
    asking: bool,
}

struct Call {
    id: QuestionId,
    app: String,
    name: String,
    since: Time,
    /// Since when it may have been heard.
    heard_from: Time,
    noticed: Duration,
    asking: bool,
    /// When it let go of the microphone.
    gone: Option<Now>,
    agreed: Option<bool>,
    /// It had its no when a recording began, so it does not hold that up.
    let_be: bool,
}

/// The call that is recorded.
struct Recorded {
    uuid: Uuid,
    /// The question that was answered with it, and so its place in the list.
    id: QuestionId,
    since: Time,
    /// "Still on the call" was said since its app let go of the microphone.
    still_on: bool,
    /// Somebody came who was not asked.
    guest_came: bool,
    /// It is over since then, and its sound may still have to be closed.
    end: Option<(Time, CallEnd)>,
}

/// What a page shows of it.
pub(crate) struct Recording {
    pub uuid: Uuid,
    pub app: String,
    pub since: Time,
    pub let_go: Option<Time>,
}

/// What was heard between an app opening the microphone and listening
/// closing it, or while Scribe spoke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Held {
    pub since: Time,
    /// `None` as long as the microphone may be open.
    pub until: Option<Time>,
    pub fate: Fate,
    /// Of Scribe's own voice: up to when it was heard.
    pub voice: Option<Time>,
    /// It is remembered as it is here.
    written: bool,
    /// What the database had of it already is held.
    holds: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fate {
    Waits,
    Keep,
    Erase,
}

pub(crate) struct Questions {
    last_id: u64,
    guest: Option<Guest>,
    /// What was pressed and is not written down yet.
    pressed: Vec<(GuestChoice, Time)>,
    /// In the order the apps came.
    calls: Vec<Call>,
    recorded: Option<Recorded>,
    /// The sound of a call that is over was told to close and did not answer.
    call_is_stuck: bool,
    /// When the last recording ended. Everyone agreed to what is before.
    recorded_until: Time,
    locked: bool,
    held: Vec<Held>,
    pub still_there: StillThere,
    /// Since when Scribe speaks.
    prompt: Option<Duration>,
    /// The user has listening on.
    on: bool,
    /// Scribe may record calls, so it asks about them with listening off too.
    records: bool,
    /// The microphone may be open. It is kept here so that an app that comes
    /// just as listening starts is never missed.
    open: bool,
    looked: Time,
}

impl Questions {
    /// As it was left. What a call prompt was still open for is erased: a
    /// crash is no yes.
    pub fn new(
        pressed: Option<(GuestChoice, Time)>,
        held: Vec<(Time, Option<Time>)>,
        still_there: StillThere,
        now: Time,
    ) -> Self {
        let mut questions = Self {
            last_id: 0,
            guest: None,
            pressed: Vec::new(),
            calls: Vec::new(),
            recorded: None,
            call_is_stuck: false,
            recorded_until: Time(i64::MIN),
            locked: false,
            held: held
                .into_iter()
                .map(|(since, until)| Held {
                    since,
                    until: Some(until.unwrap_or(now).max(since)),
                    fate: Fate::Erase,
                    voice: None,
                    written: true,
                    holds: true,
                })
                .collect(),
            still_there,
            prompt: None,
            on: false,
            records: false,
            open: false,
            looked: now,
        };
        if let Some((choice, since)) = pressed {
            if choice != GuestChoice::EveryoneSaidYes {
                questions.guest = Some(Guest {
                    id: questions.new_id(),
                    since,
                    asking: choice == GuestChoice::SomeoneIsHere,
                });
            }
        }
        questions
    }

    fn new_id(&mut self) -> QuestionId {
        self.last_id += 1;
        QuestionId(self.last_id)
    }

    // ---- What is known ----

    pub fn guest_waits(&self) -> bool {
        self.guest.is_some()
    }

    /// A call keeps the room closed: an app has the microphone, or had it a
    /// moment ago, and not everyone agreed. Or one is recorded.
    pub fn call_waits(&self) -> bool {
        self.not_agreed() || self.recorded.is_some() || self.call_is_stuck
    }

    fn not_agreed(&self) -> bool {
        self.calls.iter().any(|call| call.agreed != Some(true))
    }

    /// The guest check goes first: a call can wait for it. Whether anybody is
    /// there is said by any answer to the others.
    pub fn asked(&self) -> Option<Question> {
        if let Some(guest) = self.guest.as_ref().filter(|guest| guest.asking) {
            return Some(Question {
                id: guest.id,
                about: About::Guest,
                since: guest.since,
                answers: Vec::new(),
            });
        }
        // Put away, it still keeps listening closed.
        if self.on && self.guest_waits() {
            return None;
        }
        let mut calls = self.calls.iter();
        let waits = |call: &&Call| {
            call.asking && call.agreed.is_none() && !self.answers_for(call).is_empty()
        };
        if let Some(call) = calls.find(waits) {
            return Some(Question {
                id: call.id,
                about: About::Call {
                    app: call.name.clone(),
                },
                since: call.since,
                answers: self.answers_for(call),
            });
        }
        if !self.on {
            return None;
        }
        let (id, since, by_voice) = self.still_there.asked()?;
        Some(Question {
            id,
            about: About::StillThere { by_voice },
            since,
            answers: Vec::new(),
        })
    }

    /// What can be said about this call now. Nothing when there is nothing to
    /// decide: it is not heard, and can't be recorded either.
    fn answers_for(&self, call: &Call) -> Vec<Answer> {
        let goes_on = self.on || self.recorded.is_some();
        // Without a name from Windows there is no app to take the sound from.
        let can_record =
            self.records && !call.app.is_empty() && self.recorded.is_none() && !self.call_is_stuck;
        let mut answers = Vec::new();
        if can_record {
            answers.push(Answer::RecordThisCall);
        }
        if goes_on {
            answers.push(Answer::KeepListening);
        }
        if can_record || goes_on {
            answers.push(Answer::PauseForThisCall);
        }
        answers
    }

    /// Whether what was said then, in milliseconds, is held for a call or was
    /// said while Scribe spoke.
    pub fn holds(&self, from: i64, to: i64) -> bool {
        self.held.iter().any(|held| {
            let until = held.until.map_or(i64::MAX, Time::millis);
            held.fate != Fate::Keep && from < until && to > held.since.millis()
        })
    }

    // ---- What happens ----

    /// Every press is a check of its own: somebody else may have come.
    pub fn someone_is_here(&mut self, now: Time) {
        self.guest = Some(Guest {
            id: self.new_id(),
            since: now,
            asking: true,
        });
        self.pressed.push((GuestChoice::SomeoneIsHere, now));
        if let Some(recorded) = &mut self.recorded {
            recorded.guest_came = true;
        }
        self.end_recording(now, CallEnd::Stopped);
        self.judge();
    }

    /// Listening is turned off for good, so nobody has to be asked. The check
    /// still waits, and the key asks again.
    pub fn put_guest_away(&mut self) {
        if let Some(guest) = &mut self.guest {
            guest.asking = false;
            self.refuse_these_calls();
        }
    }

    /// Somebody is here who did not say yes, so nobody asks about the calls
    /// of this moment either once listening is off.
    fn refuse_these_calls(&mut self) {
        for call in &mut self.calls {
            call.agreed.get_or_insert(false);
        }
    }

    /// The key. Whether the guest check waits: then its question is back.
    pub fn bring_guest_back(&mut self) -> bool {
        let id = self.new_id();
        let Some(guest) = &mut self.guest else {
            return false;
        };
        if !guest.asking {
            guest.asking = true;
            guest.id = id;
        }
        true
    }

    /// Whether it answered anything. Whatever it answered, the user is there.
    pub fn answer(&mut self, question: QuestionId, answer: Answer, now: Now) -> bool {
        let took = self.take_answer(question, answer, now.time);
        if took {
            match answer {
                Answer::Stay(stay) => self.still_there.stay(Some(stay), now),
                _ => self.still_there.user(now),
            }
        }
        took
    }

    fn take_answer(&mut self, question: QuestionId, answer: Answer, now: Time) -> bool {
        match answer {
            Answer::EveryoneSaidYes | Answer::StayPaused => {
                let Some(guest) = &mut self.guest else {
                    return false;
                };
                if guest.id != question || !guest.asking {
                    return false;
                }
                if answer == Answer::EveryoneSaidYes {
                    self.guest = None;
                    self.pressed.push((GuestChoice::EveryoneSaidYes, now));
                } else {
                    guest.asking = false;
                    self.pressed.push((GuestChoice::StayPaused, now));
                    // Turned on, the key asks about the guest again, and then
                    // about the call.
                    if !self.on {
                        self.refuse_these_calls();
                    }
                }
            }
            Answer::KeepListening | Answer::PauseForThisCall => {
                let yes = answer == Answer::KeepListening;
                let is_offered =
                    |asked: Question| asked.id == question && asked.answers.contains(&answer);
                if yes && !self.asked().is_some_and(is_offered) {
                    return false;
                }
                let mut calls = self.calls.iter_mut();
                let Some(call) = calls.find(|call| call.id == question) else {
                    return false;
                };
                if call.agreed == Some(false) || !call.asking {
                    return false;
                }
                call.agreed = Some(yes);
                if !yes && self.is_recorded(question) {
                    self.end_at(now, CallEnd::Stopped);
                }
            }
            // That one takes more than an answer: `Self::record`.
            Answer::RecordThisCall => return false,
            Answer::StillHere | Answer::Stay(_) => return self.asks_if_still_there(question),
        }
        self.judge();
        true
    }

    fn asks_if_still_there(&self, question: QuestionId) -> bool {
        self.asked().is_some_and(|asked| {
            asked.id == question && matches!(asked.about, About::StillThere { .. })
        })
    }

    /// The user turned it on, which is no answer: a call it was paused for is
    /// asked about again.
    pub fn turned_on(&mut self) {
        for at in 0..self.calls.len() {
            if self.calls[at].agreed == Some(false) {
                self.calls[at].id = self.new_id();
                self.calls[at].agreed = None;
            }
        }
    }

    /// These apps have the microphone now. Whether there is one that did not
    /// have it before.
    pub fn microphone_users(&mut self, users: &[MicrophoneUser], now: Now) -> bool {
        self.drop_ended(now.steady);
        for call in &mut self.calls {
            if users.iter().all(|user| user.app != call.app) {
                call.gone.get_or_insert(now);
            }
        }
        let known = self.calls.len();
        let earliest = Time(self.looked.0 - SINCE_LAST_LOOK.as_micros() as i64);
        for user in users {
            if let Some(call) = self.calls.iter_mut().find(|call| call.app == user.app) {
                call.gone = None;
                call.name.clone_from(&user.name);
                let recorded = self.recorded.as_mut();
                if let Some(recorded) = recorded.filter(|one| one.id == call.id) {
                    recorded.still_on = false;
                }
                continue;
            }
            let since = user.since.min(now.time);
            let id = self.new_id();
            self.calls.push(Call {
                id,
                app: user.app.clone(),
                name: user.name.clone(),
                since,
                heard_from: since.max(earliest),
                noticed: now.steady,
                asking: false,
                gone: None,
                agreed: None,
                let_be: false,
            });
        }
        self.looked = now.time;
        let new = &self.calls[known..];
        let since = new.iter().map(|call| call.heard_from).min();
        if let Some(since) = since {
            self.hold(since);
        }
        self.judge();
        since.is_some()
    }

    /// Time went by. Whether a call ended that nobody records.
    pub fn tick(&mut self, now: Duration) -> bool {
        let ended = self.drop_ended(now);
        for call in &mut self.calls {
            let long = now.saturating_sub(call.noticed) >= ASK_AFTER;
            call.asking |= call.gone.is_none() && long;
        }
        let too_long = |gone: &Now| now.saturating_sub(gone.steady) >= LET_GO;
        if let Some(gone) = self.let_go_at().filter(too_long) {
            self.end_at(gone.time, CallEnd::AppLetGo);
        }
        ended
    }

    // ---- The call that is recorded ----

    /// "Record this call", as the answer to that question. From here on this
    /// call is recorded, though nothing is open yet. Returns its app, as
    /// Windows names it and as a person does. `None` when it can't be the
    /// answer: that is not asked any more, the app let go, another call is
    /// recorded, the PC is locked, the room may still be heard, or Scribe may
    /// not record calls.
    pub fn record(
        &mut self,
        question: QuestionId,
        uuid: Uuid,
        now: Now,
    ) -> Option<(String, String)> {
        let is_offered = self.asked().is_some_and(|asked| {
            asked.id == question && asked.answers.contains(&Answer::RecordThisCall)
        });
        if !is_offered || self.open || self.locked {
            return None;
        }
        let mut calls = self.calls.iter_mut();
        let call = calls.find(|call| call.id == question && call.gone.is_none())?;
        call.agreed = Some(true);
        let app = (call.app.clone(), call.name.clone());
        for call in &mut self.calls {
            call.let_be = call.agreed == Some(false);
        }
        self.recorded = Some(Recorded {
            uuid,
            id: question,
            since: now.time,
            still_on: false,
            guest_came: false,
            end: None,
        });
        // What was heard before the yes is no part of it.
        self.give_up_held();
        self.still_there.user(now);
        Some(app)
    }

    /// It could not begin after all. The question is still the same.
    pub fn is_not_recorded(&mut self) {
        let Some(recorded) = self.recorded.take() else {
            return;
        };
        if let Some(call) = self.calls.iter_mut().find(|call| call.id == recorded.id) {
            call.agreed = None;
        }
    }

    fn is_recorded(&self, id: QuestionId) -> bool {
        self.recorded.as_ref().is_some_and(|one| one.id == id)
    }

    fn recorded_call(&self) -> Option<(&Recorded, &Call)> {
        let recorded = self.recorded.as_ref()?;
        let call = self.calls.iter().find(|call| call.id == recorded.id)?;
        Some((recorded, call))
    }

    pub fn recording(&self) -> Option<Recording> {
        let (recorded, call) = self.recorded_call()?;
        Some(Recording {
            uuid: recorded.uuid,
            app: call.name.clone(),
            since: recorded.since,
            let_go: self.let_go_at().map(|gone| gone.time),
        })
    }

    /// The app it is recorded from, as Windows names it.
    pub fn recorded_app(&self) -> Option<String> {
        self.recorded_call().map(|(_, call)| call.app.clone())
    }

    /// Whether both sides of it may be open now. A guest who comes ends it, so
    /// there is none to look for here.
    pub fn may_record(&self) -> bool {
        let holds_up = |call: &Call| call.agreed != Some(true) && !call.let_be;
        self.is_recording() && !self.open && !self.calls.iter().any(holds_up)
    }

    /// One is, and nothing has ended it.
    pub fn is_recording(&self) -> bool {
        self.recorded.as_ref().is_some_and(|one| one.end.is_none())
    }

    /// Whether Scribe may record calls. Without that the one that is recorded
    /// is over.
    pub fn set_records(&mut self, records: bool, now: Time) {
        self.records = records;
        if !records {
            self.end_recording(now, CallEnd::Stopped);
        }
    }

    /// Since when its app has not had the microphone, unless the user said
    /// that the call goes on.
    fn let_go_at(&self) -> Option<Now> {
        let (recorded, call) = self.recorded_call()?;
        call.gone.filter(|_| !recorded.still_on)
    }

    /// For a crash: up to when it was sure that the call goes on.
    pub fn let_go(&self) -> Option<(Uuid, Time)> {
        let gone = self.let_go_at()?;
        let recorded = self.recorded.as_ref()?;
        Some((recorded.uuid, gone.time))
    }

    /// "Still on the call": it goes on though its app let go of the
    /// microphone, until it takes it again.
    pub fn still_on_the_call(&mut self, uuid: Uuid, now: Now) -> bool {
        let has_let_go = self.let_go_at().is_some();
        let recorded = self.recorded.as_mut();
        let goes_on = |one: &&mut Recorded| one.uuid == uuid && one.end.is_none();
        let Some(recorded) = recorded.filter(goes_on).filter(|_| has_let_go) else {
            return false;
        };
        recorded.still_on = true;
        self.still_there.user(now);
        true
    }

    /// "Stop". Whether this call was still recorded.
    pub fn stop_recording(&mut self, uuid: Uuid, now: Now) -> bool {
        let recorded = self.recorded.as_ref();
        let goes_on = recorded.is_some_and(|one| one.uuid == uuid && one.end.is_none());
        if goes_on {
            self.end_at(now.time, CallEnd::Stopped);
            self.still_there.user(now);
        }
        goes_on
    }

    /// Something else ends it. When its app had let go of the microphone
    /// before, that was the end.
    pub fn end_recording(&mut self, now: Time, by: CallEnd) {
        let at = self.let_go_at().map_or(now, |gone| gone.time.min(now));
        self.end_at(at, by);
    }

    /// The same, from something that knows only this one.
    pub fn end_this_recording(&mut self, uuid: Uuid, now: Time, by: CallEnd) {
        if self.recorded.as_ref().is_some_and(|one| one.uuid == uuid) {
            self.end_recording(now, by);
        }
    }

    /// The PC is locked or not. Nobody can say yes on a locked one.
    pub fn set_locked(&mut self, locked: bool, now: Time) {
        self.locked = locked;
        if locked {
            self.end_recording(now, CallEnd::Locked);
        }
    }

    fn end_at(&mut self, at: Time, by: CallEnd) {
        if let Some(recorded) = &mut self.recorded {
            recorded.end.get_or_insert((at.max(recorded.since), by));
        }
    }

    pub fn recording_end(&self) -> Option<(Time, CallEnd)> {
        self.recorded.as_ref()?.end
    }

    /// Both its sides are closed, or one of them `is_stuck`. When the app
    /// still has the microphone, nobody hears the rest of the call.
    pub fn recording_is_over(&mut self, is_stuck: bool, now: Now) {
        self.call_is_stuck = is_stuck;
        self.recorded_until = now.time;
        let Some(recorded) = self.recorded.take() else {
            return;
        };
        let was_locked = matches!(recorded.end, Some((_, CallEnd::Locked)));
        let asks_again = recorded.guest_came || was_locked;
        for call in &mut self.calls {
            call.let_be = false;
        }
        let id = self.new_id();
        if let Some(call) = self.calls.iter_mut().find(|call| call.id == recorded.id) {
            call.agreed = (!asks_again).then_some(false);
            // The buttons of the recording are no answer any more.
            call.id = id;
        }
        self.drop_ended(now.steady);
        self.judge();
    }

    /// The side that did not answer has closed.
    pub fn call_is_closed(&mut self, now: Time) {
        self.call_is_stuck = false;
        self.recorded_until = now;
    }

    // ---- Whether anybody is still there ----

    fn around(&self) -> Around {
        Around {
            on: self.on,
            open: self.open,
            other_question: self.guest_waits() || self.call_waits(),
            agreed_call: self.calls.iter().any(|call| call.agreed == Some(true)),
        }
    }

    /// Whether [`Self::watch`] needs to know when the PC was last used.
    pub fn wants_to_look(&self, now: Now) -> bool {
        self.still_there.wants_to_look(self.around(), now)
    }

    /// Time went by. `looked` is what [`Self::wants_to_look`] asked for. When
    /// this is a question, it was asked just now.
    pub fn watch(&mut self, looked: Option<Option<Duration>>, now: Now) -> Option<QuestionId> {
        if !self.still_there.go_on(looked, self.around(), now) {
            return None;
        }
        let id = self.new_id();
        self.still_there.ask(id, now);
        Some(id)
    }

    // ---- Scribe's own voice ----

    /// Scribe is about to ask that out loud. `false` when it must not: it is
    /// not asked any more, or not heard just now.
    pub fn prompt_begins(&mut self, question: QuestionId, now: Now) -> bool {
        if self.prompt.is_some() || !self.open || !self.asks_if_still_there(question) {
            return false;
        }
        self.prompt = Some(now.steady);
        self.hold_the_voice(now.time);
        true
    }

    /// It is quiet again, or somebody dictates since then.
    pub fn prompt_ends(&mut self, at: Time) {
        self.prompt = None;
        let of_the_voice = |held: &&mut Held| held.voice.is_some() && held.until.is_none();
        for held in self.held.iter_mut().filter(of_the_voice) {
            let until = Time(at.0 - VOICE_IS_OVER.as_micros() as i64);
            held.until = Some(until.max(held.since));
            held.voice = Some(at.max(held.since));
            held.written = false;
        }
    }

    pub fn is_speaking(&self) -> bool {
        self.prompt.is_some()
    }

    /// Nobody told that it ended, and it must have by now.
    pub fn speaks_too_long(&self, now: Duration) -> bool {
        self.prompt
            .is_some_and(|since| now.saturating_sub(since) >= LONGEST_PROMPT)
    }

    fn hold_the_voice(&mut self, mut since: Time) {
        // They are told apart by their beginning.
        while self.held.iter().any(|held| held.since == since) {
            since.0 += 1;
        }
        self.held.push(Held {
            since,
            until: None,
            fate: Fate::Erase,
            voice: Some(since),
            written: false,
            holds: false,
        });
    }

    fn drop_ended(&mut self, now: Duration) -> bool {
        let recorded = self.recorded.as_ref().map(|recorded| recorded.id);
        let is_over = |call: &Call| {
            let gone = call.gone.filter(|_| recorded != Some(call.id));
            gone.is_some_and(|gone| now.saturating_sub(gone.steady) >= SAME_CALL)
        };
        let ended = self.calls.iter().any(is_over);
        if self.calls.iter().any(|c| is_over(c) && c.agreed.is_none()) {
            self.give_up_held();
        }
        self.calls.retain(|call| !is_over(call));
        ended
    }

    // ---- What was heard since ----

    /// Whether listening may open the microphone now. If so, it counts as open
    /// until [`Self::closed`].
    pub fn may_open(&mut self, now: Time) -> bool {
        let may = !self.guest_waits() && !self.call_waits() && !self.still_there.is_gone();
        if may {
            self.open = true;
            self.still_there.opens();
            // Scribe may still be speaking.
            let held = |held: &Held| held.voice.is_some() && held.until.is_none();
            if self.prompt.is_some() && !self.held.iter().any(held) {
                self.hold_the_voice(now);
            }
        }
        may
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Listening has closed the microphone.
    pub fn closed(&mut self, now: Time) {
        self.open = false;
        self.still_there.closed(now);
        for held in self.held.iter_mut().filter(|held| held.until.is_none()) {
            let until = now.max(held.since);
            held.until = Some(until);
            held.voice = held.voice.map(|_| until);
            held.written = false;
        }
    }

    /// An app has the microphone since then: what was heard since is held, if
    /// anything was.
    fn hold(&mut self, since: Time) {
        // It is erased by its time, on both sides of a call as well.
        let since = since.max(self.recorded_until);
        let mut waiting = self.held.iter_mut();
        if let Some(held) = waiting.find(|held| held.fate == Fate::Waits) {
            if since < held.since {
                held.since = since;
                (held.written, held.holds) = (false, false);
            }
        } else if self.open {
            self.held.push(Held {
                since,
                until: None,
                fate: Fate::Waits,
                voice: None,
                written: false,
                holds: false,
            });
        }
    }

    /// Listening is on or off, whoever did it. Turned off, a recording ends
    /// with it; one that began while it was off already is not touched.
    pub fn set_on(&mut self, on: bool, now: Time) {
        if self.on && !on {
            self.end_recording(now, CallEnd::Stopped);
        }
        self.on = on;
        self.judge();
    }

    /// Nobody will say yes to what is held.
    pub fn give_up_held(&mut self) {
        for held in &mut self.held {
            if held.fate == Fate::Waits {
                held.fate = Fate::Erase;
            }
        }
    }

    fn judge(&mut self) {
        let refused = self.calls.iter().any(|call| call.agreed == Some(false));
        if refused || self.guest.is_some() || !self.on {
            self.give_up_held();
        } else if !self.not_agreed() {
            for held in &mut self.held {
                if held.fate == Fate::Waits {
                    held.fate = Fate::Keep;
                }
            }
        }
    }

    // ---- What is to be written ----

    pub fn next_pressed(&self) -> Option<(GuestChoice, Time)> {
        self.pressed.first().copied()
    }

    pub fn pressed_is_written(&mut self) {
        self.pressed.remove(0);
    }

    /// Everything held, if that is not what was written last, and since when
    /// the database has to hold what it has.
    pub fn held_to_write(&self) -> Option<(Vec<Held>, Vec<Time>)> {
        let new = self.held.iter().any(|held| !held.written);
        new.then(|| {
            let not_yet = self.held.iter().filter(|held| !held.holds);
            (self.held.clone(), not_yet.map(|held| held.since).collect())
        })
    }

    pub fn held_is_written(&mut self, written: &[Held]) {
        for held in &mut self.held {
            if let Some(as_written) = written.iter().find(|one| one.since == held.since) {
                held.holds = true;
                held.written |= as_written.until == held.until;
            }
        }
    }

    /// One to keep or erase, and the others.
    pub fn next_settled(&self) -> Option<(Held, Vec<Held>)> {
        let mut settled = self.held.iter().enumerate().filter(|(_, held)| {
            held.fate == Fate::Keep || held.fate == Fate::Erase && held.until.is_some()
        });
        let (at, held) = settled.next()?;
        let mut others = self.held.clone();
        others.remove(at);
        Some((*held, others))
    }

    pub fn is_settled(&mut self, settled: &Held) {
        self.held.retain(|held| held.since != settled.since);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: u64) -> Now {
        Now {
            time: Time(1_000_000_000 + seconds as i64 * 1_000_000),
            steady: Duration::from_secs(seconds),
        }
    }

    fn user(app: &str, since: u64) -> MicrophoneUser {
        MicrophoneUser {
            app: app.into(),
            name: app.to_uppercase(),
            since: at(since).time,
        }
    }

    fn questions(held: Vec<(Time, Option<Time>)>, now: Now) -> Questions {
        let there = StillThere::new(true, None, false, Some(Duration::ZERO), now);
        Questions::new(None, held, there, now.time)
    }

    fn listening() -> Questions {
        let mut questions = questions(Vec::new(), at(0));
        questions.set_on(true, at(0).time);
        assert!(questions.may_open(at(0).time));
        questions
    }

    fn app_asked(questions: &Questions) -> Option<String> {
        questions.asked().map(|question| match question.about {
            About::Call { app } => app,
            About::Guest => "a guest".into(),
            About::StillThere { .. } => "whether anybody is there".into(),
        })
    }

    /// Nobody touched the PC since it was turned on.
    fn alone() -> (Questions, QuestionId) {
        let mut questions = listening();
        assert!(!questions.wants_to_look(at(1199)));
        assert!(questions.wants_to_look(at(1200)));
        let ago = Some(Some(Duration::from_secs(1200)));
        let id = questions.watch(ago, at(1200)).unwrap();
        (questions, id)
    }

    fn fates(questions: &Questions) -> Vec<Fate> {
        questions.held.iter().map(|held| held.fate).collect()
    }

    #[test]
    fn a_quick_look_at_the_microphone_pauses_and_asks_nothing() {
        let mut calls = listening();
        assert!(calls.microphone_users(&[user("a", 10)], at(10)));
        assert!(calls.call_waits());
        calls.closed(at(10).time);
        calls.tick(at(11).steady);
        assert!(!calls.microphone_users(&[], at(12)));
        for second in 12..15 {
            assert!(!calls.tick(at(second).steady), "{second}");
            assert!(calls.call_waits() && calls.asked().is_none());
        }
        assert!(calls.tick(at(15).steady));
        assert!(!calls.call_waits());
        assert_eq!(fates(&calls), [Fate::Erase]);
    }

    #[test]
    fn an_app_that_comes_back_soon_is_on_the_same_call() {
        for yes in [true, false] {
            let mut calls = listening();
            calls.microphone_users(&[user("a", 10)], at(10));
            calls.closed(at(10).time);
            calls.tick(at(13).steady);
            let id = calls.asked().unwrap().id;
            let answer = match yes {
                true => Answer::KeepListening,
                false => Answer::PauseForThisCall,
            };
            assert!(calls.answer(id, answer, at(14)));
            calls.microphone_users(&[], at(20));
            assert!(!calls.microphone_users(&[user("a", 22)], at(22)));
            calls.tick(at(40).steady);
            assert_eq!((calls.asked(), calls.call_waits()), (None, !yes));
            // Later it is another one.
            calls.microphone_users(&[], at(50));
            assert!(calls.microphone_users(&[user("a", 53)], at(53)));
            assert!(calls.call_waits());
            calls.tick(at(56).steady);
            assert_ne!(calls.asked().unwrap().id, id);
            assert!(!calls.answer(id, Answer::KeepListening, at(57)));
        }
    }

    #[test]
    fn every_app_needs_its_own_yes() {
        let mut calls = listening();
        calls.microphone_users(&[user("a", 10)], at(10));
        calls.closed(at(10).time);
        calls.microphone_users(&[user("a", 10), user("b", 12)], at(12));
        calls.tick(at(20).steady);
        assert_eq!(app_asked(&calls).unwrap(), "A");
        let first = calls.asked().unwrap().id;
        assert!(calls.answer(first, Answer::KeepListening, at(21)));
        assert!(calls.call_waits());
        assert_eq!(app_asked(&calls).unwrap(), "B");
        assert_eq!(fates(&calls), [Fate::Waits]);
        let second = calls.asked().unwrap().id;
        assert!(calls.answer(second, Answer::KeepListening, at(22)));
        assert!(!calls.call_waits());
        assert_eq!(fates(&calls), [Fate::Keep]);
        // A no is possible after a yes, and there is nothing left to erase.
        assert!(calls.answer(first, Answer::PauseForThisCall, at(23)));
        assert!(calls.call_waits() && calls.asked().is_none());
        assert_eq!(fates(&calls), [Fate::Keep]);
    }

    #[test]
    fn one_that_left_without_an_answer_takes_what_was_held_with_it() {
        let mut calls = listening();
        calls.microphone_users(&[user("a", 10)], at(10));
        calls.closed(at(10).time);
        // Seen later though it came first: what it could hear is held too.
        let both = [user("a", 10), user("b", 9)];
        calls.microphone_users(&both, at(12));
        assert_eq!(calls.held[0].since, at(9).time);
        calls.tick(at(16).steady);
        calls.microphone_users(&both[1..], at(20));
        assert!(calls.tick(at(23).steady));
        assert_eq!(app_asked(&calls).unwrap(), "B");
        assert_eq!(fates(&calls), [Fate::Erase]);
    }

    #[test]
    fn a_wrong_clock_does_not_hold_the_whole_day() {
        let mut calls = listening();
        calls.microphone_users(&[], at(5_000));
        calls.microphone_users(&[user("a", 0)], at(5_010));
        let held = calls.held[0];
        assert_eq!(held.since, at(5_000 - 60).time);
        let mut calls = listening();
        calls.microphone_users(&[user("a", 500)], at(10));
        assert_eq!(calls.held[0].since, at(10).time);
    }

    #[test]
    fn nothing_is_held_when_nothing_was_heard() {
        let mut calls = questions(Vec::new(), at(0));
        calls.set_on(true, at(0).time);
        calls.microphone_users(&[user("a", 10)], at(10));
        assert!(calls.held.is_empty() && !calls.may_open(at(10).time));
        calls.tick(at(13).steady);
        // Off or paused, nobody is asked. Turned on again, a no is no answer.
        let first = calls.asked().unwrap().id;
        calls.set_on(false, at(13).time);
        assert_eq!(calls.asked(), None);
        assert!(!calls.answer(first, Answer::KeepListening, at(14)));
        calls.set_on(true, at(14).time);
        assert!(calls.answer(first, Answer::PauseForThisCall, at(15)));
        assert_eq!(calls.asked(), None);
        calls.turned_on();
        let again = calls.asked().unwrap().id;
        assert_ne!(again, first);
        assert!(calls.answer(again, Answer::KeepListening, at(16)));
        assert!(calls.may_open(at(16).time));
    }

    #[test]
    fn what_a_crash_left_is_erased() {
        let left = vec![(at(5).time, None), (at(1).time, Some(at(2).time))];
        let questions = questions(left, at(9));
        assert_eq!(fates(&questions), [Fate::Erase, Fate::Erase]);
        assert_eq!(questions.held[0].until, Some(at(9).time));
        assert!(questions.held_to_write().is_none());
        let ms = |seconds| at(seconds).time.millis();
        assert!(questions.holds(ms(8), ms(10)) && !questions.holds(ms(2), ms(5)));
    }

    /// The app "a" is recorded since second 20, and nothing is open yet.
    fn recorded() -> (Questions, Uuid) {
        let mut calls = listening();
        calls.set_records(true, at(0).time);
        calls.microphone_users(&[user("a", 10)], at(10));
        calls.closed(at(10).time);
        calls.tick(at(13).steady);
        let (id, uuid) = (calls.asked().unwrap().id, Uuid::new_v4());
        assert!(!calls.may_record());
        let app = calls.record(id, uuid, at(20)).unwrap();
        assert_eq!(app, ("a".to_string(), "A".to_string()));
        assert!(calls.may_record());
        (calls, uuid)
    }

    #[test]
    fn the_room_and_a_call_exclude_each_other() {
        let (mut calls, uuid) = recorded();
        assert!(!calls.may_open(at(21).time));
        // What was heard before the yes goes, and nothing is held after it,
        // also when another app comes.
        assert_eq!(fates(&calls), [Fate::Erase]);
        calls.microphone_users(&[user("a", 10), user("b", 30)], at(30));
        assert!(!calls.may_record() && !calls.may_open(at(30).time));
        assert_eq!(calls.held.len(), 1);
        calls.tick(at(33).steady);
        let other = calls.asked().unwrap().id;
        assert!(calls.record(other, Uuid::new_v4(), at(34)).is_none());
        assert!(calls.answer(other, Answer::KeepListening, at(35)));
        assert!(calls.may_record() && !calls.may_open(at(35).time));
        // It ended, and until its sound is closed the room is not opened.
        calls.end_this_recording(Uuid::new_v4(), at(39).time, CallEnd::Problem);
        assert!(calls.may_record(), "another one");
        calls.end_this_recording(uuid, at(40).time, CallEnd::AppClosed);
        assert!(!calls.may_record() && !calls.may_open(at(40).time));
        calls.microphone_users(&[], at(41));
        calls.recording_is_over(true, at(45));
        assert!(!calls.may_open(at(50).time), "a side does not answer");
        calls.call_is_closed(at(51).time);
        assert!(calls.may_open(at(51).time));
        // The other way around: the room is heard, so nothing is recorded.
        calls.microphone_users(&[user("c", 60)], at(60));
        calls.tick(at(63).steady);
        let third = calls.asked().unwrap().id;
        assert!(calls.record(third, Uuid::new_v4(), at(64)).is_none());
    }

    /// Listening is off, and Scribe asks about calls.
    fn only_calls() -> Questions {
        let mut calls = questions(Vec::new(), at(0));
        calls.set_records(true, at(0).time);
        calls
    }

    #[test]
    fn what_can_be_answered_depends_on_what_goes_on() {
        use Answer::{KeepListening, PauseForThisCall, RecordThisCall};
        let answers = |calls: &Questions| calls.asked().unwrap().answers;
        let (a, b) = (user("a", 10), user("b", 20));
        // Listening is on, and Scribe can't record.
        let mut calls = listening();
        calls.microphone_users(std::slice::from_ref(&a), at(10));
        calls.closed(at(10).time);
        calls.tick(at(13).steady);
        assert_eq!(answers(&calls), [KeepListening, PauseForThisCall]);
        // It can.
        calls.set_records(true, at(14).time);
        let all = [RecordThisCall, KeepListening, PauseForThisCall];
        assert_eq!(answers(&calls), all);
        // Listening is off: there is nothing to keep.
        calls.set_on(false, at(15).time);
        assert_eq!(answers(&calls), [RecordThisCall, PauseForThisCall]);
        let id = calls.asked().unwrap().id;
        assert!(!calls.answer(id, KeepListening, at(16)));
        // Another app during a recorded call is no second recording.
        calls.record(id, Uuid::new_v4(), at(17)).unwrap();
        calls.microphone_users(&[a, b], at(20));
        calls.tick(at(23).steady);
        assert_eq!(answers(&calls), [KeepListening, PauseForThisCall]);
        // Neither: nobody is asked, nor about an app Windows can't name.
        let mut calls = questions(Vec::new(), at(0));
        calls.microphone_users(&[user("c", 10)], at(10));
        calls.tick(at(13).steady);
        assert_eq!(calls.asked(), None);
        let mut calls = only_calls();
        calls.microphone_users(&[user("", 10)], at(10));
        calls.tick(at(13).steady);
        assert_eq!(calls.asked(), None);
    }

    #[test]
    fn an_app_that_had_its_no_does_not_hold_up_a_recording() {
        let mut calls = only_calls();
        let (a, b, c) = (user("a", 1), user("b", 10), user("c", 30));
        calls.microphone_users(std::slice::from_ref(&a), at(1));
        calls.tick(at(4).steady);
        let all_day = calls.asked().unwrap().id;
        assert!(calls.answer(all_day, Answer::PauseForThisCall, at(5)));
        calls.microphone_users(&[a.clone(), b.clone()], at(10));
        calls.tick(at(13).steady);
        let call = calls.asked().unwrap().id;
        calls.record(call, Uuid::new_v4(), at(14)).unwrap();
        assert!(calls.may_record());
        // Turned on meanwhile, listening wants to know about it. The
        // recording does not wait for that.
        calls.turned_on();
        calls.set_on(true, at(20).time);
        assert_eq!(app_asked(&calls).unwrap(), "A");
        assert!(calls.may_record() && !calls.may_open(at(20).time));
        // One that comes later is a gap, also after a no.
        calls.microphone_users(&[a, b, c], at(30));
        assert!(!calls.may_record());
        calls.tick(at(33).steady);
        let first = calls.asked().unwrap().id;
        assert!(calls.answer(first, Answer::PauseForThisCall, at(34)));
        assert_eq!(app_asked(&calls).unwrap(), "C");
        let last = calls.asked().unwrap().id;
        assert!(calls.answer(last, Answer::PauseForThisCall, at(35)));
        assert!(!calls.may_record() && calls.is_recording());
    }

    #[test]
    fn a_guest_check_that_was_put_away_is_about_listening_only() {
        let mut calls = only_calls();
        calls.someone_is_here(at(1).time);
        let guest = calls.asked().unwrap().id;
        calls.microphone_users(&[user("a", 2)], at(2));
        calls.tick(at(5).steady);
        // On the screen it goes first, and "Stay paused" is a no to all.
        assert_eq!(calls.asked().unwrap().id, guest);
        assert!(calls.answer(guest, Answer::StayPaused, at(6)));
        assert_eq!(calls.asked(), None);
        // The next call is asked about, and can be recorded.
        calls.microphone_users(&[user("a", 2), user("b", 20)], at(20));
        calls.tick(at(23).steady);
        let call = calls.asked().unwrap().id;
        calls.record(call, Uuid::new_v4(), at(24)).unwrap();
        assert!(calls.may_record() && calls.guest_waits());
        // After Stop it is not asked about again.
        calls.end_recording(at(30).time, CallEnd::Stopped);
        calls.recording_is_over(false, at(30));
        assert_eq!(calls.asked(), None);
    }

    #[test]
    fn the_first_end_of_a_recording_counts() {
        let (mut calls, uuid) = recorded();
        calls.set_locked(true, at(50).time);
        calls.end_recording(at(40).time, CallEnd::Quit);
        assert!(!calls.stop_recording(uuid, at(60)));
        let end = Some((at(50).time, CallEnd::Locked));
        assert_eq!(calls.recording_end(), end);
        // Never before its beginning, whatever the clock says.
        let (mut calls, _) = recorded();
        calls.end_recording(at(5).time, CallEnd::Stopped);
        assert_eq!(calls.recording_end().unwrap().0, at(20).time);
    }

    #[test]
    fn what_was_agreed_to_in_a_call_is_never_held() {
        let (mut calls, _) = recorded();
        calls.end_recording(at(40).time, CallEnd::AppClosed);
        calls.microphone_users(&[], at(40));
        calls.recording_is_over(false, at(41));
        calls.tick(at(43).steady);
        assert!(calls.may_open(at(44).time));
        // This one says that it has had the microphone since long before.
        calls.microphone_users(&[user("b", 25)], at(45));
        assert_eq!(calls.held.last().unwrap().since, at(41).time);
    }

    #[test]
    fn a_yes_for_one_guest_is_none_for_the_next() {
        let mut questions = listening();
        questions.someone_is_here(at(1).time);
        let first = questions.asked().unwrap();
        assert_eq!((first.about, first.since), (About::Guest, at(1).time));
        questions.someone_is_here(at(5).time);
        for answer in [
            Answer::EveryoneSaidYes,
            Answer::KeepListening,
            Answer::StillHere,
        ] {
            assert!(!questions.answer(first.id, answer, at(6)));
        }
        assert!(questions.guest_waits());
        let second = questions.asked().unwrap().id;
        assert!(questions.answer(second, Answer::StayPaused, at(7)));
        assert_eq!(questions.asked(), None);
        // The button that was put away is no answer any more.
        assert!(!questions.answer(second, Answer::EveryoneSaidYes, at(8)));
        assert!(questions.bring_guest_back());
        let back = questions.asked().unwrap().id;
        assert!(questions.answer(back, Answer::EveryoneSaidYes, at(9)));
        assert!(!questions.guest_waits() && !questions.bring_guest_back());
        let pressed: Vec<_> = questions.pressed.iter().map(|(what, _)| *what).collect();
        use GuestChoice::*;
        assert_eq!(
            pressed,
            [SomeoneIsHere, SomeoneIsHere, StayPaused, EveryoneSaidYes]
        );
    }

    #[test]
    fn the_guest_and_the_call_are_asked_about_before_who_is_there() {
        let (mut questions, id) = alone();
        assert_eq!(app_asked(&questions).unwrap(), "whether anybody is there");
        questions.microphone_users(&[user("a", 1210)], at(1210));
        questions.closed(at(1210).time);
        questions.tick(at(1213).steady);
        assert_eq!(app_asked(&questions).unwrap(), "A");
        // The button of the one that is not shown does nothing.
        assert!(!questions.answer(id, Answer::StillHere, at(1214)));
        // Answering this one says that somebody is there.
        let call = questions.asked().unwrap().id;
        assert!(questions.answer(call, Answer::KeepListening, at(1215)));
        assert_eq!(questions.asked(), None);
        assert!(!questions.answer(id, Answer::StillHere, at(1216)));
        assert!(!questions.wants_to_look(at(9_000)), "a call agreed to");

        let (mut questions, _) = alone();
        questions.someone_is_here(at(1220).time);
        assert_eq!(app_asked(&questions).unwrap(), "a guest");
    }

    #[test]
    fn what_scribe_says_itself_is_held_and_erased() {
        let (mut questions, id) = alone();
        assert!(!questions.prompt_begins(QuestionId(99), at(1200)));
        assert!(questions.prompt_begins(id, at(1201)));
        assert!(!questions.prompt_begins(id, at(1202)), "it speaks already");
        let ms = |seconds| at(seconds).time.millis();
        assert!(questions.holds(ms(1202), ms(1203)));
        assert!(questions.next_settled().is_none());
        // The microphone was closed and opened again meanwhile.
        questions.closed(at(1202).time);
        assert!(questions.may_open(at(1202).time));
        questions.prompt_ends(at(1206).time);
        assert_eq!(fates(&questions), [Fate::Erase, Fate::Erase]);
        assert!(questions.holds(ms(1205), ms(1206)));
        // The next phrase reaches back over the cut a little, and its sound
        // may have come in late.
        assert!(!questions.holds(ms(1206) - 200 - 250, ms(1208)));
        let ends: Vec<_> = questions.held.iter().map(|held| held.voice).collect();
        assert_eq!(ends, [Some(at(1202).time), Some(at(1206).time)]);
        // One that never ended.
        assert!(questions.prompt_begins(id, at(1210)));
        assert!(!questions.speaks_too_long(at(1239).steady));
        assert!(questions.speaks_too_long(at(1240).steady));
    }
}
