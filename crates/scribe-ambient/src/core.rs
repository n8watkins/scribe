//! The part that writes: it stores what the listener heard and did not hear,
//! and decides which phrases belong to a dictation. All of it happens under
//! one lock, with the one [`AmbientStore`] that writes.
//!
//! **Dictations.** A phrase belongs to a dictation when at least half of it
//! lies in dictations, and to the one that has most of it. So a word said
//! just before the key was pressed stays talk, though the cut comes a moment
//! later. While a dictation is not settled its phrases are held. Whose a
//! phrase is gets asked again whenever something new is known: when the
//! dictation ends, when it is saved or gone, and for phrases that arrive
//! late.
//!
//! This is exact when the app reports the start and the end at once, since
//! the microphone's phrase is cut there. Reported late, a sentence of about a
//! second right at the edge can end up on the wrong side: a phrase keeps up
//! to a second of the sound before its first word.
//!
//! **Calls.** What was heard since an app opened the microphone is held
//! first, before any dictation has it: `questions.rs` says since when, and
//! whether it is kept. Any part of a phrase in that time is enough. That it
//! is to be held is written down before anything else is, so no text is made
//! of it, and a crash finds what to erase. The same goes for what is heard
//! while Scribe itself speaks, and that is always erased.
//!
//! **A recorded call** has a line of its own ([`FromCall`]): what both sides
//! told, and behind it the end of the call. So the end is stored after all
//! that came before it, also when the database did not work for a while. It
//! never touches what the room accounts for. A phrase of Me belongs to a
//! dictation as one of the room does; one of Them belongs to nobody.

use std::{
    collections::{HashSet, VecDeque},
    sync::{atomic::Ordering, Arc, Mutex},
    time::Duration,
};

use chrono::{DateTime, FixedOffset, Utc};
use crossbeam_channel::Receiver;
use scribe_ambient_audio::{
    self as audio, call_sound, Clock, Event, Gap, Rules, Scorer, Space, State as Hearing, Time,
    Track,
};
use scribe_ambient_store::{
    self as store, Added, AmbientStore, Arrival, CallEnd, Captures, DeletionId, DictationId, Item,
    KeepFor, Moment, NewCall, NewDictation, NewPhrase, PhraseId, Reason, Source, StretchKind, Uuid,
    LONGEST_PHRASE,
};

use crate::{
    app::{App, Dictated, News, Stop},
    calls,
    engine::{lock, Parts, Shown},
    memory::{self, Memory, Mode, OpenGap, Session},
    questions::{Fate, Held, Questions},
    still_there::Unconfirmed,
};

/// How long a deletion can be undone.
pub(crate) const UNDO: Duration = Duration::from_secs(10);
/// How often what is left of a deletion is tried again.
const FINISH_ERASING: Duration = Duration::from_secs(3 * 60);
/// The same for a call nobody agreed to.
const FINISH_ERASING_CALL: Duration = Duration::from_secs(10);
const KEEP: Duration = Duration::from_secs(24 * 60 * 60);
const KEEP_AGAIN: Duration = Duration::from_secs(10 * 60);
const ALIVE: Duration = Duration::from_secs(60);
/// How often the app is asked about a dictation that is not settled.
const ASK: Duration = Duration::from_secs(60);
/// A dictation that takes this long to be saved no longer keeps text waiting.
/// Its phrases stay held.
const SAVING: Duration = Duration::from_secs(10 * 60);
/// A gap in a call is written down once it is this long, for a crash. To
/// change the microphone takes no time worth a row.
const GAP_IS_REAL: Duration = Duration::from_secs(1);

/// What a recorded call told, in the order it happened.
#[derive(Clone)]
pub(crate) struct FromCall {
    pub call: Uuid,
    pub what: OfCall,
}

#[derive(Clone)]
pub(crate) enum OfCall {
    Heard(Track, Event),
    Captures(call_sound::Captures),
    /// Both sides were closed before this was told.
    End(Time, CallEnd),
}

/// The call that is recorded, as far as the database is concerned.
struct Recorded {
    call: Uuid,
    /// Of Me and Them: what is not over, and whether it is written down.
    gaps: [Option<CallGap>; 2],
    space: Space,
}

struct CallGap {
    reason: Reason,
    since: Time,
    written: bool,
}

pub(crate) struct Core {
    pub store: AmbientStore,
    pub app: Arc<dyn App>,
    pub clock: Arc<dyn Clock>,
    pub stop: Arc<Stop>,
    pub shown: Arc<Mutex<Shown>>,
    pub news: Arc<Mutex<Vec<News>>>,
    questions: Arc<Mutex<Questions>>,
    /// What the listener told and is not stored yet.
    inbox: Receiver<Event>,
    waiting: VecDeque<Event>,
    /// The same for the sides of a call.
    from_calls: Receiver<FromCall>,
    calls_wait: VecDeque<FromCall>,
    recorded: Option<Recorded>,
    /// What [`Questions::let_go`] says, as it was written down last.
    let_go: Option<(Uuid, Time)>,
    /// Everything before this was heard or is in a gap.
    heard_until: Option<Time>,
    gap: Option<OpenGap>,
    /// Nobody had said yet that somebody was there when Scribe ended.
    unconfirmed: Option<Unconfirmed>,
    /// Since when this listener hears nothing. The gap may be older: it goes
    /// on over a restart.
    deaf_since: Option<Time>,
    sessions: Vec<Session>,
    /// Whether listening is on and not kept from it by an away reason.
    wanted: bool,
    space: Space,
    /// The end of the last phrase, in the room or on either side of a call.
    last_phrase: Time,
    /// Deletions that can still be undone, and until when.
    open_deletions: Vec<(DeletionId, Duration)>,
    finish_erasing: Duration,
    keep_due: Duration,
    alive_due: Duration,
    pub text: TextQueue,
}

/// How the background text is doing.
#[derive(Default)]
pub(crate) struct TextQueue {
    /// Nothing is started before this.
    pub wait_until: Duration,
    /// Phrases that failed in a row.
    pub failed: u32,
    /// The engine had trouble: once it works again, what failed gets another
    /// try.
    pub trouble: bool,
    pub retried: Option<Duration>,
}

/// Who a phrase belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    /// Nobody yet: it was heard since an app opened the microphone, or while
    /// Scribe spoke.
    Call,
    /// A dictation that is not settled, by its place in the list.
    Session(usize),
    /// One the Timeline has already.
    Stored(DictationId),
    /// The one that is being settled.
    This,
}

/// What the core shares with the rest of the engine.
pub(crate) struct Shared {
    pub stop: Arc<Stop>,
    pub shown: Arc<Mutex<Shown>>,
    pub news: Arc<Mutex<Vec<News>>>,
    pub questions: Arc<Mutex<Questions>>,
}

impl Core {
    pub fn new(
        store: AmbientStore,
        memory: Memory,
        parts: &Parts,
        shared: Shared,
        inbox: Receiver<Event>,
        from_calls: Receiver<FromCall>,
    ) -> Self {
        let clock = Arc::clone(&parts.clock);
        let now = clock.now().steady;
        Self {
            store,
            app: Arc::clone(&parts.app),
            clock,
            stop: shared.stop,
            shown: shared.shown,
            news: shared.news,
            questions: shared.questions,
            inbox,
            waiting: VecDeque::new(),
            from_calls,
            calls_wait: VecDeque::new(),
            recorded: None,
            let_go: memory.let_go,
            heard_until: memory.heard_until,
            gap: memory.gap,
            unconfirmed: memory.unanswered.and_then(|left| left.unconfirmed),
            deaf_since: None,
            sessions: memory.sessions,
            wanted: false,
            space: Space::Enough,
            last_phrase: Time(0),
            open_deletions: Vec::new(),
            finish_erasing: now + FINISH_ERASING,
            keep_due: now,
            alive_due: now + ALIVE,
            // What failed before the start gets another try as well.
            text: TextQueue {
                trouble: true,
                ..TextQueue::default()
            },
        }
    }

    // ---- What a crash left ----

    /// Stores the phrases no row was made for, and accounts for the time
    /// before the crash. Returns up to when everything is accounted for, for
    /// a new listener.
    ///
    /// The audio side looks at files the store does not know, so it never
    /// opens one of a deleted phrase; and what it finds is added the way a
    /// new phrase is, so one from deleted minutes is erased and one from a
    /// dictation is held.
    pub fn take_in(
        &mut self,
        mode: Mode,
        rules: &Rules,
        scorer: &mut dyn Scorer,
    ) -> store::Result<Time> {
        self.drain();
        let known = |uuid| {
            self.store.knows(uuid).unwrap_or_else(|error| {
                // Better found at the next start than taken in though it was
                // deleted.
                log::error!("All-day listening can't look up a phrase: {error}");
                true
            })
        };
        let folder = self.store.folder().to_path_buf();
        let found = audio::recover(&folder, &*self.clock, rules, scorer, &known)?;
        for phrase in &found {
            if let Err(error) = self.add_phrase(phrase) {
                log::error!("A phrase from before the start can't be stored: {error}");
            }
        }
        self.account(mode, &found)
    }

    /// Every moment before the start was heard or gets a reason.
    fn account(&mut self, mode: Mode, found: &[audio::Phrase]) -> store::Result<Time> {
        let now = self.clock.now().time;
        let Some(mut until) = self.heard_until else {
            return Ok(now);
        };
        if let Some(Unconfirmed { from, until: end }) = self.unconfirmed {
            // It was open until the gap began, or up to the last thing heard.
            // In a gap from before it nothing was heard to be confirmed.
            let heard = found.iter().map(|phrase| phrase.end).fold(until, Time::max);
            let end = end.or(self.gap.map(|gap| gap.since)).unwrap_or(heard);
            self.add_unconfirmed(from, end.min(now))?;
            self.unconfirmed = None;
        }
        let paused = mode != Mode::On;
        // A pause simply goes on while Scribe is not running.
        let goes_on = |gap: OpenGap| paused && gap.reason == Reason::Paused;
        if let Some(gap) = self.gap.filter(|gap| !goes_on(*gap)) {
            // Nobody wrote down when it ended: when something was heard
            // again, or not before the engine last saw it.
            let heard = found.iter().map(|phrase| phrase.start);
            let heard = heard.filter(|start| *start >= gap.since).min();
            // Without a word since the last start it is one stretch with the
            // one that ends now.
            if heard.is_some() || gap.reason != Reason::NotRunning {
                let end = heard.unwrap_or(gap.alive).max(gap.since);
                self.add_stretch(gap.reason, gap.since, end)?;
                until = until.max(end);
            }
            self.set_gap(None)?;
        }
        for phrase in found {
            until = until.max(phrase.end);
        }
        until = until.min(now);
        self.mark(until)?;
        if !paused {
            return Ok(until);
        }
        if self.gap.is_none() {
            self.set_gap(Some(OpenGap {
                reason: Reason::Paused,
                since: until,
                alive: now,
            }))?;
        }
        Ok(now)
    }

    // ---- What the listener tells ----

    /// Stores what the listener told since the last time. What can't be
    /// stored now stays in line, in order.
    pub fn drain(&mut self) {
        self.waiting.extend(self.inbox.try_iter());
        self.calls_wait.extend(self.from_calls.try_iter());
        if let Err(error) = self.hold_for_calls() {
            log::error!("What was heard during a call can't be held yet: {error}");
            lock(&self.shown).not_saved = true;
            return;
        }
        let mut stored = true;
        while let Some(event) = self.waiting.front().cloned() {
            match self.handle(event) {
                Ok(()) => {}
                Err(error @ (store::Error::BadTimes | store::Error::BadAudioPath(_))) => {
                    log::error!("All-day listening told nonsense: {error}");
                }
                Err(error) => {
                    log::error!("All-day listening can't store what it heard: {error}");
                    stored = false;
                    break;
                }
            }
            self.waiting.pop_front();
        }
        while let Some(told) = self.calls_wait.front().cloned() {
            match self.handle_call(told) {
                Ok(()) => {}
                Err(
                    error @ (store::Error::BadTimes
                    | store::Error::BadAudioPath(_)
                    | store::Error::NotFound),
                ) => log::error!("A call told nonsense: {error}"),
                Err(error) => {
                    log::error!("What a call told can't be stored: {error}");
                    stored = false;
                    break;
                }
            }
            self.calls_wait.pop_front();
        }
        lock(&self.shown).not_saved = !stored;
    }

    // ---- A recorded call ----

    /// Writes a call down, before anything of it is recorded. What was heard
    /// before the yes is erased first: no such stretch is open during a call.
    pub fn begin_call(&mut self, call: &NewCall<'_>) -> store::Result<()> {
        self.settle_questions()?;
        self.store.begin_call(call)?;
        self.recorded = Some(Recorded {
            call: call.uuid,
            gaps: [None, None],
            space: Space::Enough,
        });
        self.sessions_are_heard()
    }

    fn handle_call(&mut self, told: FromCall) -> store::Result<()> {
        let call = told.call;
        match told.what {
            OfCall::Captures(captures) => {
                let captures = match captures {
                    call_sound::Captures::App => Captures::App,
                    call_sound::Captures::Everything => Captures::Everything,
                };
                self.store.set_captures(call, captures)
            }
            OfCall::Heard(track, event) => self.handle_side(call, track, event),
            OfCall::End(at, by) => {
                match self.write_call_gaps(Duration::ZERO) {
                    // The end matters more than a gap with a wrong time.
                    Err(store::Error::BadTimes) => log::error!("A call told a wrong gap"),
                    written => written?,
                }
                // Otherwise it ended already, or it is deleted.
                let _ = self.store.end_call(call, utc(at), by)?;
                self.recorded.take_if(|recorded| recorded.call == call);
                Ok(())
            }
        }
    }

    fn handle_side(&mut self, call: Uuid, track: Track, event: Event) -> store::Result<()> {
        match event {
            Event::Phrase(phrase) => self.add_call_phrase(call, track, &phrase),
            // From the moment it was made to its first sound.
            Event::Gap(gap) if gap.reason == audio::Reason::Off => Ok(()),
            Event::Gap(gap) => {
                let reason = reason_for(gap.reason, Reason::Call);
                let (from, to) = (self.moment(gap.start), Some(utc(gap.end)));
                let side = calls::side(track);
                self.store.add_call_gap(call, side, reason, from, to)?;
                self.set_call_gap(call, track, None);
                Ok(())
            }
            Event::State(Hearing::NotHearing { reason, since }) => {
                self.end_call_gap(call, track)?;
                let gap = (reason != audio::Reason::Off).then_some(CallGap {
                    reason: reason_for(reason, Reason::Call),
                    since,
                    written: false,
                });
                self.set_call_gap(call, track, gap);
                Ok(())
            }
            Event::State(Hearing::Listening) => self.end_call_gap(call, track),
            Event::State(Hearing::Starting) | Event::StillNotHearing(_) | Event::HeardUntil(_) => {
                Ok(())
            }
            Event::Space(space) => {
                let before = self.space();
                if let Some(recorded) = self.recorded.as_mut().filter(|one| one.call == call) {
                    recorded.space = space;
                }
                self.tell_space(before);
                Ok(())
            }
        }
    }

    fn set_call_gap(&mut self, call: Uuid, track: Track, gap: Option<CallGap>) {
        if let Some(recorded) = self.recorded.as_mut().filter(|one| one.call == call) {
            recorded.gaps[track as usize] = gap;
        }
    }

    /// A side tells no gap that took no time at all.
    fn end_call_gap(&mut self, call: Uuid, track: Track) -> store::Result<()> {
        let recorded = self.recorded.as_ref().filter(|one| one.call == call);
        let gap = recorded.and_then(|one| one.gaps[track as usize].as_ref());
        if let Some(gap) = gap.filter(|gap| gap.written) {
            let (reason, from, to) = (gap.reason, self.moment(gap.since), utc(gap.since));
            let side = calls::side(track);
            self.store
                .add_call_gap(call, side, reason, from, Some(to))?;
        }
        self.set_call_gap(call, track, None);
        Ok(())
    }

    /// Writes down the gaps that are not over and at least this long.
    fn write_call_gaps(&mut self, at_least: Duration) -> store::Result<()> {
        let now = self.clock.now().time;
        for track in Track::BOTH {
            let Some(recorded) = &self.recorded else {
                return Ok(());
            };
            let Some(gap) = &recorded.gaps[track as usize] else {
                continue;
            };
            if gap.written || now.since(gap.since) < at_least {
                continue;
            }
            let (call, reason, from) = (recorded.call, gap.reason, self.moment(gap.since));
            let side = calls::side(track);
            self.store.add_call_gap(call, side, reason, from, None)?;
            let recorded = self.recorded.as_mut();
            if let Some(gap) = recorded.and_then(|one| one.gaps[track as usize].as_mut()) {
                gap.written = true;
            }
        }
        Ok(())
    }

    fn add_call_phrase(
        &mut self,
        call: Uuid,
        track: Track,
        phrase: &audio::Phrase,
    ) -> store::Result<()> {
        self.last_phrase = self.last_phrase.max(phrase.end);
        let owner = match track {
            Track::Me => self.owner(phrase.start.millis(), phrase.end.millis(), None)?,
            Track::Them => None,
        };
        let side = calls::side(track);
        let new = calls::new_phrase(call, side, phrase, arrives(owner, phrase));
        let added = self.store.add_call_phrase(call, side, &new)?;
        self.join_if_stored(added, owner)
    }

    /// The room and a call look at the same drive.
    fn space(&self) -> Space {
        let of_call = self.recorded.as_ref().map(|one| one.space);
        worse(self.space, of_call.unwrap_or(Space::Enough))
    }

    fn tell_space(&self, before: Space) {
        let space = self.space();
        if level(space) > level(before) {
            lock(&self.news).push(News::Space(space));
        }
    }

    // ---- The room ----

    fn handle(&mut self, event: Event) -> store::Result<()> {
        match event {
            Event::Phrase(phrase) => {
                self.add_phrase(&phrase)?;
                self.mark(phrase.end)?;
            }
            Event::Gap(gap) => self.gap_is_over(gap)?,
            Event::State(Hearing::NotHearing { reason, since }) => {
                self.deaf_since = Some(since);
                let reason = self.reason(reason);
                let same = self.gap.is_some_and(|gap| gap.reason == reason);
                if self.heard_until.is_some() && !same {
                    self.end_open_gap(since)?;
                    let alive = self.clock.now().time;
                    self.set_gap(Some(OpenGap {
                        reason,
                        since,
                        alive,
                    }))?;
                }
            }
            Event::State(Hearing::Listening) => {
                if let Some(since) = self.deaf_since {
                    self.end_open_gap(since)?;
                }
            }
            // The gap it was in ends with the first sound.
            Event::State(Hearing::Starting) => {}
            Event::StillNotHearing(reason) => lock(&self.news).push(News::NotHearing(reason)),
            Event::HeardUntil(until) => self.mark(until)?,
            Event::Space(space) => {
                let before = self.space();
                self.space = space;
                self.tell_space(before);
            }
        }
        Ok(())
    }

    fn gap_is_over(&mut self, gap: Gap) -> store::Result<()> {
        if self.heard_until.is_none() {
            return Ok(());
        }
        let mut reason = self.reason(gap.reason);
        let mut since = gap.start;
        if let Some(open) = self.gap {
            // The moment between the start and the pause that goes on.
            if reason == Reason::NotRunning && open.reason != reason {
                return Ok(());
            }
            // It may have begun before this start of Scribe.
            (reason, since) = (open.reason, open.since);
        }
        self.add_stretch(reason, since, gap.end)?;
        self.mark(gap.end)?;
        self.set_gap(None)
    }

    /// The listener tells no gap when it was deaf for no time at all. One
    /// that is open from before its start ends all the same.
    fn end_open_gap(&mut self, end: Time) -> store::Result<()> {
        if let Some(gap) = self.gap {
            self.add_stretch(gap.reason, gap.since, end)?;
            self.set_gap(None)?;
        }
        Ok(())
    }

    fn reason(&self, reason: audio::Reason) -> Reason {
        reason_for(reason, lock(&self.shown).away_reason())
    }

    fn add_stretch(&mut self, reason: Reason, from: Time, to: Time) -> store::Result<()> {
        if to <= from {
            return Ok(());
        }
        let kind = match reason {
            Reason::Paused
            | Reason::Locked
            | Reason::NobodyAnswered
            | Reason::Call
            | Reason::Guest => StretchKind::Away,
            _ => StretchKind::Gap,
        };
        let from = self.moment(from);
        self.store.add_stretch(kind, Some(reason), from, utc(to))
    }

    /// "Not at the PC".
    fn add_unconfirmed(&mut self, from: Time, to: Time) -> store::Result<()> {
        self.add_over_talk(StretchKind::Unconfirmed, from, to)
    }

    fn add_over_talk(&mut self, kind: StretchKind, from: Time, to: Time) -> store::Result<()> {
        if to <= from {
            return Ok(());
        }
        let from = self.moment(from);
        self.store.add_stretch(kind, None, from, utc(to))
    }

    fn mark(&mut self, until: Time) -> store::Result<()> {
        self.heard_until = Some(until);
        memory::save_heard_until(&mut self.store, until)
    }

    fn set_gap(&mut self, gap: Option<OpenGap>) -> store::Result<()> {
        if self.gap != gap {
            memory::save_gap(&mut self.store, gap)?;
            self.gap = gap;
        }
        Ok(())
    }

    fn add_phrase(&mut self, phrase: &audio::Phrase) -> store::Result<()> {
        self.last_phrase = self.last_phrase.max(phrase.end);
        let owner = self.owner(phrase.start.millis(), phrase.end.millis(), None)?;
        let added = self.store.add_phrase(&NewPhrase {
            uuid: phrase.id,
            source: Source::Room,
            started_at: moment(phrase.start, phrase.utc_offset),
            ended_at: utc(phrase.end),
            arrives: arrives(owner, phrase),
            audio: Some(phrase.path.clone()),
        })?;
        self.join_if_stored(added, owner)
    }

    fn join_if_stored(
        &mut self,
        added: Added<PhraseId>,
        owner: Option<Owner>,
    ) -> store::Result<()> {
        if let (Added::Kept(id), Some(Owner::Stored(dictation))) = (added, owner) {
            self.join(dictation, id)?;
        }
        Ok(())
    }

    // ---- Questions ----

    /// Writes down what is held for a call, and holds what the database has
    /// of it already. Until that is done nothing else is stored.
    fn hold_for_calls(&mut self) -> store::Result<()> {
        let Some((held, not_yet)) = lock(&self.questions).held_to_write() else {
            return Ok(());
        };
        memory::save_held(&mut self.store, &held)?;
        for since in not_yet {
            self.store.hold_since(utc(since))?;
        }
        lock(&self.questions).held_is_written(&held);
        Ok(())
    }

    /// The oldest phrase that waits for its text, or first the oldest that
    /// may be the answer to the question whether anybody is there.
    pub fn next_pending(&self) -> store::Result<Option<store::Phrase>> {
        let asked = {
            let questions = lock(&self.questions);
            // One of a call may still be among them.
            if questions.held_to_write().is_some() {
                return Ok(None);
            }
            questions.still_there.listens_since()
        };
        if let Some(asked) = asked {
            let answer = self.store.next_pending_since(utc(asked))?;
            if answer.is_some() {
                return Ok(answer);
            }
        }
        self.store.next_pending()
    }

    /// The background text of a phrase, which stays talk either way.
    pub fn may_answer(&self, phrase: &store::Phrase, text: &str) {
        let (began, _) = span(phrase);
        let ended = Time(phrase.ended_at.timestamp_micros());
        let now = self.clock.now();
        let mut questions = lock(&self.questions);
        questions.still_there.heard(text, began, ended, now);
    }

    /// Writes down what was pressed in the guest check, keeps or erases what
    /// was held for a call that is settled, and labels the time nobody
    /// confirmed. What fails is tried again with the next [`Self::tick`].
    pub fn settle_questions(&mut self) -> store::Result<()> {
        loop {
            let next = lock(&self.questions).next_pressed();
            let Some((choice, at)) = next else { break };
            self.store.add_guest_check(choice, utc(at))?;
            lock(&self.questions).pressed_is_written();
        }
        loop {
            let next = lock(&self.questions).next_settled();
            let Some((held, others)) = next else { break };
            if let (Fate::Erase, Some(until)) = (held.fate, held.until) {
                self.erase_held(&held, until)?;
                if let Some(end) = held.voice {
                    self.add_over_talk(StretchKind::Playback, held.since, end)?;
                }
            }
            memory::save_held(&mut self.store, &others)?;
            lock(&self.questions).is_settled(&held);
            self.sort_held()?;
        }
        // The label first: a crash in between writes the same one again.
        let label = lock(&self.questions).still_there.next_unconfirmed();
        if let Some((from, to)) = label {
            self.add_unconfirmed(from, to)?;
            let mut questions = lock(&self.questions);
            questions.still_there.unconfirmed_is_written(from);
        }
        let new = lock(&self.questions).still_there.next_to_remember();
        if let Some(unanswered) = new {
            memory::save_unanswered(&mut self.store, unanswered)?;
            let mut questions = lock(&self.questions);
            questions.still_there.is_remembered(unanswered);
        }
        let let_go = lock(&self.questions).let_go();
        // Until its end is stored, a crash must still find it. The end is told
        // before `questions` forgets the call.
        let waits = !self.calls_wait.is_empty() || !self.from_calls.is_empty();
        if let_go != self.let_go && (let_go.is_some() || !waits) {
            memory::save_let_go(&mut self.store, let_go)?;
            self.let_go = let_go;
        }
        Ok(())
    }

    /// Nobody agreed to it, or it is Scribe's own voice, so there is no undo.
    /// The time stays erased: what still comes of it is not stored.
    fn erase_held(&mut self, held: &Held, until: Time) -> store::Result<()> {
        // Closed in the moment it began: nothing was heard, and a dictation
        // may have begun in it.
        if held.voice.unwrap_or(until).millis() <= held.since.millis() {
            return Ok(());
        }
        let now = self.clock.now();
        // The database counts in milliseconds and takes no empty stretch. No
        // longer than it was: a dictation may have begun the moment it ended.
        let to = until.max(Time(held.since.0 + 1_000));
        let range = store::What::Range(utc(held.since), utc(to));
        let Some(deletion) = self.store.delete(range, utc(now.time.max(to)))? else {
            return Ok(());
        };
        self.erase_now(deletion.id)
    }

    /// Erases what this deletion hides without the time to undo it. Should
    /// that fail, it is due again at once.
    fn erase_now(&mut self, deletion: DeletionId) -> store::Result<()> {
        let now = self.clock.now();
        self.open_deletions.push((deletion, now.steady));
        let erased = self.store.erase(deletion)?;
        self.open_deletions.retain(|(id, _)| *id != deletion);
        if !erased.finished {
            self.finish_erasing = now.steady + FINISH_ERASING_CALL;
        }
        Ok(())
    }

    // ---- Dictations ----

    pub fn begin_dictation(&mut self, id: &str, start: Time) -> store::Result<()> {
        // The id is one line of what is remembered.
        let id = id.replace(['\n', '\r'], " ");
        self.stop.dictating.store(true, Ordering::SeqCst);
        if self.sessions.iter().all(|session| session.id != id) {
            self.sessions.push(Session {
                id,
                start,
                end: None,
                heard: self.wanted || self.recorded.is_some(),
                asked: self.clock.now().steady,
                over: None,
            });
        }
        memory::save_sessions(&mut self.store, &self.sessions)?;
        // What was heard since is here already when the app is late.
        let mut said = Vec::new();
        let from = utc(start) - LONGEST_PHRASE;
        for phrase in self.store.read(from, DateTime::<Utc>::MAX_UTC)?.phrases {
            let (from, to) = span(&phrase);
            if let Some(Owner::Session(_)) = self.owner(from, to, None)? {
                said.push(phrase.id);
            }
        }
        self.store.hold(&said)
    }

    /// Whether this dictation is still being recorded, as far as is known.
    pub fn is_recording(&self, id: &str) -> bool {
        self.sessions
            .iter()
            .any(|session| session.id == id && session.end.is_none())
    }

    pub fn end_dictation(&mut self, id: &str, end: Time) -> store::Result<()> {
        let now = self.clock.now().steady;
        let session = self.sessions.iter_mut().find(|session| session.id == id);
        let Some(session) = session else {
            return Ok(());
        };
        session.end = Some(end.max(session.start));
        session.over = Some(now);
        session.asked = now;
        memory::save_sessions(&mut self.store, &self.sessions)?;
        self.sort_held()
    }

    /// The dictation was saved, or never will be. Also for one the engine was
    /// never told of: a recording without text that gets one hours later is
    /// saved under a new session.
    pub fn settle(&mut self, id: &str, became: Dictated) -> store::Result<()> {
        let at = self.sessions.iter().position(|session| session.id == id);
        match became {
            Dictated::Underway => {
                if let Some(at) = at {
                    self.sessions[at].asked = self.clock.now().steady;
                }
                return Ok(());
            }
            Dictated::Gone => {}
            Dictated::Saved(dictation) => match self.cover(at, &dictation) {
                Err(store::Error::BadTimes) => {
                    log::error!("A dictation came with impossible times: its phrases stay talk");
                }
                covered => covered?,
            },
        }
        if let Some(at) = at {
            self.sessions.remove(at);
            memory::save_sessions(&mut self.store, &self.sessions)?;
        }
        self.sort_held()?;
        self.check_stop();
        Ok(())
    }

    fn cover(&mut self, session: Option<usize>, dictation: &NewDictation) -> store::Result<()> {
        let (from, to) = (dictation.started_at.to_utc(), dictation.ended_at);
        let window = Some((from.timestamp_millis(), to.timestamp_millis(), session));
        let mut said = Vec::new();
        let mut phrases = self.store.held()?;
        if from < to {
            phrases.extend(self.store.read(from - LONGEST_PHRASE, to)?.phrases);
        }
        for phrase in phrases {
            let (from, to) = span(&phrase);
            if self.owner(from, to, window)? == Some(Owner::This) {
                said.push(phrase.id);
            }
        }
        // One made while listening was off is not on the Timeline, unless it
        // is there already and got new text.
        let heard = session.is_some_and(|at| self.sessions[at].heard);
        if !heard && said.is_empty() {
            let copy = self.store.copy_of(&dictation.history_id)?;
            if !matches!(copy[..], [Item::Dictation(_)]) {
                return Ok(());
            }
        }
        self.store.hold(&said)?;
        let added = self.store.cover(dictation, &said)?;
        match added {
            Added::Kept(_) => self.audio_may_go(&said),
            Added::Deleted => Ok(()),
        }
    }

    /// Every held phrase that no longer belongs to an unsettled dictation is
    /// talk again, or joins the dictation it came too late for.
    pub fn sort_held(&mut self) -> store::Result<()> {
        let mut talk = Vec::new();
        for phrase in self.store.held()? {
            let (from, to) = span(&phrase);
            match self.owner(from, to, None)? {
                Some(Owner::Stored(id)) => self.join(id, phrase.id)?,
                Some(_) => {}
                None => talk.push(phrase.id),
            }
        }
        if talk.is_empty() {
            return Ok(());
        }
        self.store.release(&talk)
    }

    /// A phrase that came too late for its dictation.
    fn join(&mut self, dictation: DictationId, phrase: PhraseId) -> store::Result<()> {
        self.store.cover_more(dictation, &[phrase])?;
        self.audio_may_go(&[phrase])
    }

    /// Erases the audio of phrases that got text, if it is not to be kept.
    /// The others keep theirs.
    pub fn audio_may_go(&mut self, phrases: &[PhraseId]) -> store::Result<()> {
        let full = level(self.space()) >= level(Space::TextOnly);
        if full || self.app.keep().audio == KeepFor::Days(0) {
            self.store.drop_audio(phrases)?;
        }
        Ok(())
    }

    /// `this` is the dictation being settled, in milliseconds, and its place
    /// among the sessions.
    fn owner(
        &self,
        from: i64,
        to: i64,
        this: Option<(i64, i64, Option<usize>)>,
    ) -> store::Result<Option<Owner>> {
        if lock(&self.questions).holds(from, to) {
            return Ok(Some(Owner::Call));
        }
        let mut windows = Vec::new();
        for (at, session) in self.sessions.iter().enumerate() {
            if this.is_none_or(|(_, _, own)| own != Some(at)) {
                let end = session.end.map_or(i64::MAX, Time::millis);
                windows.push((Owner::Session(at), session.start.millis(), end));
            }
        }
        if let Some((start, end, _)) = this {
            windows.push((Owner::This, start, end));
        }
        let (Some(first), Some(last)) = (
            DateTime::from_timestamp_millis(from),
            DateTime::from_timestamp_millis(to),
        ) else {
            return Ok(None);
        };
        for stored in self.store.dictations_over(first, last)? {
            let start = stored.started_at.timestamp_millis();
            let end = stored.ended_at.timestamp_millis();
            windows.push((Owner::Stored(stored.id), start, end));
        }
        Ok(most_of(from, to, &windows))
    }

    pub fn has_session(&self, id: &str) -> bool {
        self.sessions.iter().any(|session| session.id == id)
    }

    /// The dictations the app is to be asked about now.
    pub fn due_to_ask(&mut self, all: bool) -> Vec<String> {
        let now = self.clock.now().steady;
        let mut ids = Vec::new();
        for session in &mut self.sessions {
            if all || now.saturating_sub(session.asked) >= ASK {
                session.asked = now;
                ids.push(session.id.clone());
            }
        }
        ids
    }

    /// Whether text has to wait for a dictation.
    pub fn check_stop(&self) {
        let now = self.clock.now().steady;
        let dictating = self.sessions.iter().any(|session| {
            session
                .over
                .is_none_or(|over| now.saturating_sub(over) < SAVING)
        });
        self.stop.dictating.store(dictating, Ordering::SeqCst);
    }

    // ---- On, off, and what is due ----

    /// Remembers what the user wants. Turned on for the first time, the day
    /// begins here.
    pub fn set_mode(&mut self, mode: Mode) -> store::Result<()> {
        let now = self.clock.now().time;
        if mode == Mode::On {
            if self.heard_until.is_none() {
                self.mark(now)?;
                self.set_gap(Some(OpenGap {
                    reason: Reason::Paused,
                    since: now,
                    alive: now,
                }))?;
            } else if let Some(gap) = self.gap {
                self.set_gap(Some(OpenGap { alive: now, ..gap }))?;
            }
        }
        memory::save_mode(&mut self.store, mode)
    }

    pub fn set_wanted(&mut self, wanted: bool) -> store::Result<()> {
        self.wanted = wanted;
        match wanted {
            true => self.sessions_are_heard(),
            false => Ok(()),
        }
    }

    /// The dictations under way are heard from now on, in the room or in a
    /// call.
    fn sessions_are_heard(&mut self) -> store::Result<()> {
        // One that is over and still being saved was not heard.
        let unheard = |session: &&mut Session| !session.heard && session.end.is_none();
        let mut changed = false;
        for session in self.sessions.iter_mut().filter(unheard) {
            session.heard = true;
            changed = true;
        }
        if changed {
            memory::save_sessions(&mut self.store, &self.sessions)?;
        }
        Ok(())
    }

    /// What is due, one long thing at a time: the lock is free in between.
    pub fn tick(&mut self) {
        self.check_stop();
        if let Err(error) = self.settle_questions() {
            log::error!("An answer can't be written down yet: {error}");
        }
        if let Err(error) = self.write_call_gaps(GAP_IS_REAL) {
            log::error!("A gap in a call can't be written down yet: {error}");
        }
        if let Err(error) = self.do_due() {
            log::error!("All-day listening can't tidy up: {error}");
        }
    }

    fn do_due(&mut self) -> store::Result<()> {
        let now = self.clock.now();
        if now.steady >= self.alive_due {
            self.alive_due = now.steady + ALIVE;
            // A pause goes on without anyone looking.
            if let Some(gap) = self.gap.filter(|gap| gap.reason != Reason::Paused) {
                let alive = now.time;
                self.set_gap(Some(OpenGap { alive, ..gap }))?;
            }
        }
        let due = |(_, until): &(DeletionId, Duration)| now.steady >= *until;
        if let Some(at) = self.open_deletions.iter().position(due) {
            let (id, _) = self.open_deletions[at];
            let _ = self.store.erase(id)?;
            self.open_deletions.remove(at);
        } else if now.steady >= self.finish_erasing {
            self.finish_erasing = now.steady + FINISH_ERASING;
            let _ = self.store.finish_erasing()?;
        } else if now.steady >= self.keep_due {
            self.keep_due = now.steady + KEEP_AGAIN;
            if self
                .store
                .keep_step(self.app.keep(), utc(now.time))?
                .is_some()
            {
                self.keep_due = now.steady + KEEP;
            } else {
                self.keep_due = now.steady;
            }
        }
        Ok(())
    }

    /// The Keep setting is another one: [`Self::tick`] looks at it next.
    pub fn keep_is_due(&mut self) {
        self.keep_due = Duration::ZERO;
    }

    // ---- Deleting ----

    pub fn delete(&mut self, what: store::What<'_>) -> store::Result<Option<store::Deletion>> {
        let now = self.clock.now();
        let deletion = self.store.delete(what, utc(now.time))?;
        if let Some(deletion) = &deletion {
            self.open_deletions.push((deletion.id, now.steady + UNDO));
        }
        Ok(deletion)
    }

    /// The Timeline's copies of these entries of History, for good and at
    /// once. Gives how many there were; after an error all of them are still
    /// there.
    pub fn erase_copies_of(&mut self, history_ids: &[String]) -> store::Result<usize> {
        let copies = self.store.copies_of(history_ids)?;
        let items: Vec<_> = copies.iter().map(|c| Item::Dictation(c.id)).collect();
        if items.is_empty() {
            return Ok(0);
        }
        let now = utc(self.clock.now().time);
        if let Some(deletion) = self.store.delete(store::What::Items(&items), now)? {
            // No page and no search shows them any more.
            if let Err(error) = self.erase_now(deletion.id) {
                log::error!("What was deleted in History is erased here later: {error}");
            }
        }
        Ok(items.len())
    }

    /// Up to now, and never into what is said from now on: a phrase keeps a
    /// little of the sound before its first word.
    pub fn delete_last(&mut self, length: Duration) -> store::Result<Option<store::Deletion>> {
        const LEAD: i64 = 500_000;
        let now = self.clock.now().time;
        let to = Time(now.0 - LEAD).max(self.last_phrase.min(now));
        let from = Time(now.0 - length.as_micros() as i64);
        self.delete(store::What::Range(utc(from), utc(to)))
    }

    pub fn undo(&mut self, id: DeletionId) -> store::Result<bool> {
        let undone = self.store.undo(id)?;
        self.open_deletions.retain(|(open, _)| *open != id);
        // A dictation may have been settled meanwhile.
        self.sort_held()?;
        Ok(undone)
    }

    pub fn open_gap(&self) -> Option<OpenGap> {
        self.gap
    }

    fn moment(&self, time: Time) -> Moment {
        moment(time, self.clock.local_offset(time))
    }
}

/// Who has most of a phrase, if the windows have at least half of it.
fn most_of(from: i64, to: i64, windows: &[(Owner, i64, i64)]) -> Option<Owner> {
    let mut all = 0;
    let mut most = None;
    let mut seen = HashSet::new();
    for (owner, start, end) in windows {
        let shared = to.min(*end) - from.max(*start);
        if shared <= 0 || !seen.insert((*start, *end)) {
            continue;
        }
        all += shared;
        if most.is_none_or(|(_, so_far)| shared > so_far) {
            most = Some((*owner, shared));
        }
    }
    most.filter(|_| 2 * all >= to - from)
        .map(|(owner, _)| owner)
}

fn span(phrase: &store::Phrase) -> (i64, i64) {
    (
        phrase.started_at.timestamp_millis(),
        phrase.ended_at.timestamp_millis(),
    )
}

fn arrives(owner: Option<Owner>, phrase: &audio::Phrase) -> Arrival {
    match (owner.is_some(), phrase.worth_text) {
        (false, true) => Arrival::Pending,
        (false, false) => Arrival::Faint,
        (true, true) => Arrival::Held,
        (true, false) => Arrival::HeldFaint,
    }
}

/// `away` is what kept it closed when the listener was only told to rest.
pub(crate) fn reason_for(reason: audio::Reason, away: Reason) -> Reason {
    use audio::Reason as Heard;
    match reason {
        Heard::Off | Heard::Paused => Reason::Paused,
        Heard::Away => away,
        Heard::NotRunning => Reason::NotRunning,
        Heard::Asleep => Reason::Asleep,
        Heard::NoMicrophone => Reason::Unplugged,
        Heard::Muted => Reason::Muted,
        Heard::DiskFull => Reason::DiskFull,
        Heard::NoSound | Heard::Lost | Heard::NotSaved => Reason::Problem,
    }
}

/// The one with less room.
pub(crate) fn worse(one: Space, other: Space) -> Space {
    match level(one) >= level(other) {
        true => one,
        false => other,
    }
}

fn level(space: Space) -> u8 {
    match space {
        Space::Enough => 0,
        Space::Low => 1,
        Space::TextOnly => 2,
        Space::Full => 3,
    }
}

pub(crate) fn utc(time: Time) -> DateTime<Utc> {
    DateTime::from_timestamp_micros(time.0).unwrap_or_default()
}

pub(crate) fn moment(time: Time, offset: i32) -> Moment {
    let zone = FixedOffset::east_opt(offset)
        .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC is an offset"));
    utc(time).with_timezone(&zone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phrase_belongs_to_the_dictation_that_has_most_of_it() {
        let (one, two) = (Owner::Session(0), Owner::Session(1));
        let windows = [(one, 1_000, 5_000), (two, 6_000, i64::MAX)];
        let owner = |from, to| most_of(from, to, &windows);
        assert!(owner(0, 900).is_none());
        // Cut a moment after the key was pressed.
        assert!(owner(0, 1_200).is_none());
        assert!(owner(500, 1_500) == Some(one));
        assert!(owner(4_000, 5_200) == Some(one));
        // Over the end of one and into the next.
        assert!(owner(4_500, 7_000) == Some(two));
        assert!(owner(3_000, 6_500) == Some(one));
        assert!(owner(5_000, 6_000).is_none());
        assert!(owner(9_000, 9_000).is_none());
    }
}
