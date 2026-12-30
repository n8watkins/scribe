//! "Is anybody still there?": the question that ends listening when the user
//! went away and left the microphone on. docs/ROADMAP.md, "Pausing when
//! you're away", is the plan.
//!
//! **A sign of the user** is a key or the mouse, anything clicked in Scribe,
//! unlocking the PC, and the start of a dictation. A call everyone agreed to
//! is one all the time. After [`ALONE`] without a sign, or when the screen
//! goes off, somebody is asked, and after [`ANSWER_WITHIN`] without an answer
//! the user is gone. The next sign answers, brings listening back and starts
//! the count again.
//!
//! **"Keep listening"**, said while it is asked, is worth another [`ALONE`],
//! [`SPOKEN_IN_A_ROW`] times and then no more: only the user can touch the
//! PC, and anybody can say two words.
//!
//! **When it is asked.** Only while the microphone may be open, and never
//! while a dictation is recorded, a call everyone agreed to goes on, or the
//! user said "I'm staying". The time runs on through all of that but the
//! call. So it is asked at once when listening comes back by itself after a
//! pause and nobody touched the PC for so long.
//!
//! **Nobody is asked after sleep or a start of Scribe** when the last sign is
//! as old as that, or the screen went off before the PC slept: Windows wakes
//! and starts by itself at night. The user is gone until the next sign.
//!
//! **What nobody confirmed** ([`Unconfirmed`]) lies between the last sign, or
//! the last "keep listening", and the moment the microphone closed. It exists
//! once somebody was asked, and a sign before the time is up takes it away
//! again.
//!
//! **The PC is looked at** ([`StillThere::wants_to_look`]) once when somebody
//! is to be asked, once after a start or sleep, and every second while an
//! answer is waited for or the user is gone and nothing else keeps the
//! microphone closed. Otherwise never.

use std::time::Duration;

use scribe_ambient_audio::{Now, Time};

use crate::questions::QuestionId;

/// How long without a sign of the user. A guess of the plan's.
const ALONE: Duration = Duration::from_secs(20 * 60);
const ANSWER_WITHIN: Duration = Duration::from_secs(2 * 60);
const SPOKEN_IN_A_ROW: u32 = 3;
/// The only words Scribe ever takes as an answer.
const ANSWER: [&str; 2] = ["keep", "listening"];
const LOOK: Duration = Duration::from_secs(1);
/// Windows tells the time of the last input to about 16 ms, and it is asked
/// for a moment later. The same input is not taken for a newer one.
const SAME_INPUT: Duration = Duration::from_millis(250);
/// A PC that is awake this long after it said it goes to sleep stayed awake,
/// or woke without a word: as the listener has it.
const AWAKE_AFTER: Duration = Duration::from_secs(60);

/// "I'm staying": nobody is asked for so long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stay {
    OneHour,
    TwoHours,
    /// The lock ends the others too.
    UntilLocked,
}

/// A moment by both clocks. The steady one, in microseconds, decides; it is
/// below zero for what was before Scribe started.
#[derive(Debug, Clone, Copy)]
struct At {
    time: Time,
    steady: i64,
}

impl At {
    fn new(now: Now) -> Self {
        Self {
            time: now.time,
            steady: now.steady.as_micros() as i64,
        }
    }

    fn earlier(self, by: Duration) -> Self {
        let by = by.as_micros() as i64;
        Self {
            time: Time(self.time.0.saturating_sub(by)),
            steady: self.steady.saturating_sub(by),
        }
    }

    fn later(self, by: Duration) -> Self {
        Self {
            time: self.time.plus(by),
            steady: self.steady.saturating_add(by.as_micros() as i64),
        }
    }

    fn is_past(self, now: At) -> bool {
        now.steady >= self.steady
    }

    /// Whether this is an input that came after `other`.
    fn is_newer(self, other: At) -> bool {
        self.steady > other.later(SAME_INPUT).steady
    }
}

#[derive(Debug, Clone, Copy)]
enum State {
    There,
    Asking { id: QuestionId, since: At },
    Gone,
}

#[derive(Debug, Clone, Copy)]
enum Staying {
    Until(At),
    UntilLocked,
}

/// Talk that nobody confirmed being at the PC for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unconfirmed {
    pub from: Time,
    /// When the microphone closed. `None` as long as it may be open.
    pub until: Option<Time>,
}

/// What has to be known after a crash as long as nobody answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unanswered {
    /// As long as it is not on the Timeline.
    pub unconfirmed: Option<Unconfirmed>,
    /// The last sign of the user: only a later one brings listening back.
    pub sign: Time,
}

/// What else goes on.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Around {
    /// The user has listening on.
    pub on: bool,
    /// The microphone may be open.
    pub open: bool,
    /// Another question keeps it closed.
    pub other_question: bool,
    /// Everyone agreed to a call that goes on.
    pub agreed_call: bool,
}

pub(crate) struct StillThere {
    /// The setting. `false` leaves it to the lock alone.
    rule: bool,
    state: State,
    /// The last sign of the user, or the last "keep listening".
    sign: At,
    /// Before this nothing was heard, or nobody had to confirm it.
    from: Time,
    /// "Keep listening" since the last sign.
    spoken: u32,
    /// Since when the screen is off, if that was not answered.
    dark: Option<At>,
    staying: Option<Staying>,
    locked: bool,
    /// The PC slept, or Scribe started, and nobody has looked since.
    unsure: bool,
    /// It said it goes to sleep, and not yet that it woke.
    asleep: Option<At>,
    /// The dictations being recorded.
    dictations: Vec<String>,
    looks_at: i64,
    unconfirmed: Option<Unconfirmed>,
    remembered: Option<Unanswered>,
    /// The microphone may have to be opened or closed.
    changed: bool,
}

impl StillThere {
    /// At the start of Scribe. `last_input` is how long ago the PC was used,
    /// if that was looked at: it is not when nothing would listen now.
    pub fn new(
        rule: bool,
        left: Option<Unanswered>,
        locked: bool,
        last_input: Option<Duration>,
        now: Now,
    ) -> Self {
        let now = At::new(now);
        let sign = last_input.map_or(now, |ago| now.earlier(ago));
        let back =
            |left: Unanswered| last_input.is_some() && sign.time > left.sign.plus(SAME_INPUT);
        let gone = rule
            && (last_input.is_some_and(|ago| ago >= ALONE) || left.is_some_and(|left| !back(left)));
        Self {
            rule,
            state: if gone { State::Gone } else { State::There },
            sign,
            // What was heard before this start is not confirmed either.
            from: sign.time,
            spoken: 0,
            dark: None,
            staying: None,
            locked,
            unsure: last_input.is_none(),
            asleep: None,
            dictations: Vec::new(),
            looks_at: 0,
            unconfirmed: None,
            remembered: left,
            changed: false,
        }
    }

    // ---- What is known ----

    /// Nobody answered, and there was no sign of the user since.
    pub fn is_gone(&self) -> bool {
        matches!(self.state, State::Gone)
    }

    /// The question, since when it is asked, and whether words can answer it.
    pub fn asked(&self) -> Option<(QuestionId, Time, bool)> {
        match self.state {
            State::Asking { id, since } => Some((id, since.time, self.spoken < SPOKEN_IN_A_ROW)),
            _ => None,
        }
    }

    /// An answer in words may be among the phrases that began since then.
    pub fn listens_since(&self) -> Option<Time> {
        let (_, since, by_voice) = self.asked()?;
        by_voice.then_some(since)
    }

    /// Whether the microphone may have to be opened or closed for it.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    fn is_due(&self, now: At) -> bool {
        // Only then an input after it can be told from one before.
        let dark = |dark: At| dark.later(2 * SAME_INPUT).is_past(now);
        self.dark.is_some_and(dark) || self.sign.later(ALONE).is_past(now)
    }

    fn stays(&self, now: At) -> bool {
        match self.staying {
            Some(Staying::Until(until)) => !until.is_past(now),
            Some(Staying::UntilLocked) => true,
            None => false,
        }
    }

    /// Whether [`Self::go_on`] needs to know when the PC was last used.
    pub fn wants_to_look(&self, around: Around, now: Now) -> bool {
        let now = At::new(now);
        if !self.rule || !around.on || self.locked || self.sleeps(now) {
            return false;
        }
        let second = now.steady >= self.looks_at;
        match self.state {
            // Before the microphone is opened again after sleep, too.
            State::There if self.unsure => !around.other_question,
            State::There => self.may_ask(around, now),
            // A last time before it is too late.
            State::Asking { since, .. } => second || since.later(ANSWER_WITHIN).is_past(now),
            State::Gone => second && !around.other_question,
        }
    }

    fn may_ask(&self, around: Around, now: At) -> bool {
        around.open
            && !around.agreed_call
            && self.dictations.is_empty()
            && self.is_due(now)
            && !self.stays(now)
    }

    fn sleeps(&self, now: At) -> bool {
        self.asleep
            .is_some_and(|since| !since.later(AWAKE_AFTER).is_past(now))
    }

    // ---- What happens ----

    /// Time went by. `looked` is how long ago the PC was last used, if
    /// [`Self::wants_to_look`] asked for it, and `None` in it when Windows
    /// can't say. Returns whether to ask: then [`Self::ask`] is next.
    pub fn go_on(&mut self, looked: Option<Option<Duration>>, around: Around, now: Now) -> bool {
        // The PC may have been locked while it was looked at.
        let looked = looked.filter(|_| self.wants_to_look(around, now));
        let now = At::new(now);
        if let Some(Staying::Until(until)) = self.staying.filter(|_| !self.stays(now)) {
            self.staying = None;
            self.from = self.from.max(until.time);
        }
        if around.agreed_call && !self.unsure && matches!(self.state, State::There) {
            self.sign = now;
            self.spoken = 0;
            return false;
        }
        let Some(last_input) = looked else {
            self.time_is_up(now);
            return false;
        };
        self.looks_at = now.later(LOOK).steady;
        self.looked(last_input, now);
        self.time_is_up(now);
        if !matches!(self.state, State::There) {
            return false;
        }
        // The screen may have stayed off through sleep.
        let alone = self.dark.is_some() || self.is_due(now);
        if std::mem::take(&mut self.unsure) && last_input.is_some() && alone {
            self.is_gone_now();
            return false;
        }
        if self.spoken > 0 {
            self.dark = None;
        }
        self.may_ask(around, now)
    }

    fn looked(&mut self, last_input: Option<Duration>, now: At) {
        let input = last_input.map(|ago| now.earlier(ago));
        if let Some(input) = input.filter(|input| input.is_newer(self.sign)) {
            self.is_here(input);
        }
    }

    fn time_is_up(&mut self, now: At) {
        if let State::Asking { since, .. } = self.state {
            if since.later(ANSWER_WITHIN).is_past(now) {
                self.is_gone_now();
            }
        }
    }

    fn is_gone_now(&mut self) {
        self.state = State::Gone;
        self.changed = true;
    }

    pub fn ask(&mut self, id: QuestionId, now: Now) {
        self.state = State::Asking {
            id,
            since: At::new(now),
        };
        self.unconfirmed = Some(Unconfirmed {
            from: self.sign.time.max(self.from),
            until: None,
        });
        self.changed = true;
    }

    /// The user did something in Scribe, or unlocked the PC.
    pub fn user(&mut self, now: Now) {
        self.is_here(At::new(now));
    }

    fn is_here(&mut self, at: At) {
        if at.steady >= self.sign.steady {
            self.sign = at;
        }
        self.spoken = 0;
        self.unsure = false;
        // The screen may have gone off since.
        self.dark = self.dark.filter(|dark| !at.is_newer(*dark));
        match self.state {
            State::There => return,
            State::Asking { .. } => self.unconfirmed = None,
            State::Gone => self.closed(at.time),
        }
        self.state = State::There;
        self.changed = true;
    }

    /// The text of a phrase from the room, and when it was said.
    pub fn heard(&mut self, text: &str, began: i64, ended: Time, now: Now) {
        let State::Asking { since, .. } = self.state else {
            return;
        };
        let in_time = began >= since.time.millis();
        if !in_time || self.spoken >= SPOKEN_IN_A_ROW || !is_the_answer(text) {
            return;
        }
        let now = At::new(now);
        let said = now.earlier(now.time.since(ended));
        self.sign = At {
            steady: said.steady.max(since.steady),
            time: ended,
        };
        self.spoken += 1;
        self.dark = None;
        self.unconfirmed = None;
        self.state = State::There;
        self.changed = true;
    }

    pub fn stay(&mut self, stay: Option<Stay>, now: Now) {
        self.user(now);
        let until = |hours: u64| At::new(now).later(Duration::from_secs(hours * 3600));
        self.staying = stay.map(|stay| match stay {
            Stay::OneHour => Staying::Until(until(1)),
            Stay::TwoHours => Staying::Until(until(2)),
            Stay::UntilLocked => Staying::UntilLocked,
        });
    }

    /// Listening is not used any more.
    pub fn turned_off(&mut self, now: Now) {
        self.stay(None, now);
    }

    pub fn set_rule(&mut self, rule: bool, now: Now) {
        if self.rule != rule {
            self.rule = rule;
            self.user(now);
        }
    }

    /// After "keep listening" it asks only if the PC was used since: that was
    /// worth its time whatever the screen does.
    pub fn screen(&mut self, off: bool, now: Now) {
        self.dark = off.then(|| self.dark.unwrap_or(At::new(now)));
    }

    /// Whether to look once more before [`Self::locks`], [`Self::sleep`] or
    /// the end: locking the PC takes a key.
    pub fn wants_a_last_look(&self) -> bool {
        self.rule && matches!(self.state, State::Asking { .. })
    }

    pub fn last_look(&mut self, last_input: Option<Duration>, now: Now) {
        self.looked(last_input, At::new(now));
    }

    /// Nobody can answer any more: Scribe closes.
    pub fn leave(&mut self, now: Now) {
        if let State::Asking { .. } = self.state {
            self.closed(now.time);
            self.is_gone_now();
        }
    }

    pub fn locks(&mut self, now: Now) {
        self.locked = true;
        self.staying = None;
        self.leave(now);
    }

    pub fn unlocks(&mut self, now: Now) {
        if std::mem::take(&mut self.locked) {
            self.user(now);
        }
    }

    pub fn sleep(&mut self, now: Now) {
        self.staying = None;
        self.leave(now);
        self.unsure = true;
        self.asleep = Some(At::new(now));
    }

    pub fn wake(&mut self) {
        self.asleep = None;
    }

    /// Its beginning is a sign of the user. Its end is none.
    pub fn dictation_began(&mut self, session: &str, now: Now) {
        self.user(now);
        if self.dictations.iter().all(|known| known != session) {
            self.dictations.push(session.to_string());
        }
    }

    pub fn dictation_is_over(&mut self, session: &str) {
        self.dictations.retain(|known| known != session);
    }

    // ---- The microphone ----

    /// Listening opens the microphone.
    pub fn opens(&mut self) {
        if let Some(unconfirmed) = &mut self.unconfirmed {
            if matches!(self.state, State::Asking { .. }) {
                unconfirmed.until = None;
            }
        }
    }

    /// It does so after a pause or an absence, and not to change the device.
    pub fn came_back(&mut self, now: Time) {
        self.from = self.from.max(now);
    }

    pub fn closed(&mut self, now: Time) {
        if let Some(unconfirmed) = &mut self.unconfirmed {
            unconfirmed.until.get_or_insert(now.max(unconfirmed.from));
        }
    }

    // ---- What is to be written ----

    /// For the Timeline: nobody answered, and the microphone is closed.
    pub fn next_unconfirmed(&self) -> Option<(Time, Time)> {
        if matches!(self.state, State::Asking { .. }) {
            return None;
        }
        let Unconfirmed { from, until } = self.unconfirmed?;
        Some((from, until?))
    }

    pub fn unconfirmed_is_written(&mut self, from: Time) {
        self.unconfirmed = self.unconfirmed.filter(|one| one.from != from);
    }

    /// What a crash must find, if that is not what was written last.
    pub fn next_to_remember(&self) -> Option<Option<Unanswered>> {
        let there = matches!(self.state, State::There) && self.unconfirmed.is_none();
        let unanswered = (!there).then_some(Unanswered {
            unconfirmed: self.unconfirmed,
            sign: self.sign.time,
        });
        (unanswered != self.remembered).then_some(unanswered)
    }

    pub fn is_remembered(&mut self, unanswered: Option<Unanswered>) {
        self.remembered = unanswered;
    }
}

/// Exactly the two words, however they are written.
fn is_the_answer(text: &str) -> bool {
    let words = text.split(|letter: char| !letter.is_alphanumeric());
    words
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .eq(ANSWER)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_two_words_are_an_answer() {
        for yes in [
            "keep listening",
            "Keep listening.",
            " KEEP, listening! ",
            "\"Keep listening\"\n",
        ] {
            assert!(is_the_answer(yes), "{yes}");
        }
        for no in [
            "",
            "...",
            "listening",
            "keep",
            "keeplistening",
            "listening keep",
            "please keep listening to me",
            "keep on listening",
            "Keep listening. Keep listening.",
            "Don't keep listening",
            "Scribe is still recording. Say keep listening, or I will pause.",
        ] {
            assert!(!is_the_answer(no), "{no}");
        }
    }

    fn at(seconds: u64) -> Now {
        Now {
            time: Time(1_000_000_000_000 + seconds as i64 * 1_000_000),
            steady: Duration::from_secs(seconds),
        }
    }

    const MINUTE: u64 = 60;
    const LISTENING: Around = Around {
        on: true,
        open: true,
        other_question: false,
        agreed_call: false,
    };

    /// Scribe started at 0, when the PC was in use.
    fn there() -> StillThere {
        StillThere::new(true, None, false, Some(Duration::ZERO), at(0))
    }

    /// One look, if it wants one, with the last input at that second.
    fn go_on(there: &mut StillThere, input: u64, now: u64) -> bool {
        let looks = there.wants_to_look(LISTENING, at(now));
        let looked = looks.then(|| Some(Duration::from_secs(now - input)));
        let asks = there.go_on(looked, LISTENING, at(now));
        if asks {
            there.ask(QuestionId::of_a_test(now), at(now));
        }
        asks
    }

    #[test]
    fn the_pc_is_looked_at_only_when_it_matters() {
        let mut there = there();
        for second in 0..20 * MINUTE {
            assert!(!there.wants_to_look(LISTENING, at(second)), "{second}");
        }
        // It was used five minutes ago: that is enough for the next fifteen.
        assert!(!go_on(&mut there, 15 * MINUTE, 20 * MINUTE));
        assert!(!there.wants_to_look(LISTENING, at(35 * MINUTE - 1)));
        assert!(go_on(&mut there, 15 * MINUTE, 35 * MINUTE));
        // Once a second for an answer, and as long as the user is gone.
        assert!(!there.wants_to_look(LISTENING, at(35 * MINUTE)));
        assert!(!go_on(&mut there, 15 * MINUTE, 37 * MINUTE));
        assert!(there.is_gone());
        assert!(!there.wants_to_look(LISTENING, at(37 * MINUTE)));
        assert!(there.wants_to_look(LISTENING, at(37 * MINUTE + 1)));
        for around in [
            Around {
                on: false,
                ..LISTENING
            },
            Around {
                other_question: true,
                ..LISTENING
            },
        ] {
            assert!(!there.wants_to_look(around, at(60 * MINUTE)));
        }
        there.locks(at(60 * MINUTE));
        assert!(!there.wants_to_look(LISTENING, at(61 * MINUTE)));
        there.unlocks(at(62 * MINUTE));
        assert!(!there.is_gone());
        there.set_rule(false, at(62 * MINUTE));
        assert!(!there.wants_to_look(LISTENING, at(600 * MINUTE)));
    }

    #[test]
    fn the_same_input_is_no_new_one() {
        let mut there = there();
        assert!(go_on(&mut there, 0, 20 * MINUTE));
        // Windows' own clock is a little off each time.
        let now = at(20 * MINUTE + 5);
        let ago = Duration::from_millis(1_205_000 - 60);
        assert!(!there.go_on(Some(Some(ago)), LISTENING, now));
        assert!(there.asked().is_some());
        let ago = Duration::from_millis(400);
        assert!(!there.go_on(Some(Some(ago)), LISTENING, at(20 * MINUTE + 6)));
        assert!(there.asked().is_none() && !there.is_gone());
        assert_eq!(there.next_unconfirmed(), None);
    }

    /// Without an answer from Windows, clicks and dictations still count.
    #[test]
    fn a_pc_that_tells_nothing_asks_all_the_same() {
        let mut there = StillThere::new(true, None, false, None, at(0));
        assert!(!there.go_on(Some(None), LISTENING, at(1)));
        assert!(there.go_on(Some(None), LISTENING, at(20 * MINUTE)));
        there.ask(QuestionId::of_a_test(1), at(20 * MINUTE));
        there.user(at(21 * MINUTE));
        assert!(!there.wants_to_look(LISTENING, at(40 * MINUTE)));
        assert!(there.wants_to_look(LISTENING, at(41 * MINUTE)));
    }

    #[test]
    fn a_screen_that_goes_off_asks_unless_the_pc_is_used_after_it() {
        let mut there = there();
        // Off five minutes after the last key.
        there.screen(true, at(5 * MINUTE));
        assert!(!there.wants_to_look(LISTENING, at(5 * MINUTE)));
        assert!(go_on(&mut there, 0, 5 * MINUTE + 1));
        // It coming on again is no answer.
        there.screen(false, at(5 * MINUTE + 10));
        assert!(!go_on(&mut there, 0, 5 * MINUTE + 11));
        assert!(there.asked().is_some());
        assert!(!go_on(&mut there, 5 * MINUTE + 12, 5 * MINUTE + 12));
        assert!(there.asked().is_none());
        // Off and on before anybody could be asked.
        there.screen(true, at(6 * MINUTE));
        there.screen(false, at(6 * MINUTE));
        assert!(!go_on(&mut there, 6 * MINUTE, 6 * MINUTE + 1));
        // Somebody works on with the screen off.
        there.screen(true, at(6 * MINUTE + 10));
        assert!(!go_on(&mut there, 6 * MINUTE + 11, 6 * MINUTE + 11));
        there.screen(false, at(6 * MINUTE + 20));
        // The key that turns it off comes just before.
        there.screen(true, at(7 * MINUTE));
        assert!(go_on(&mut there, 7 * MINUTE, 7 * MINUTE + 1));
    }

    #[test]
    fn after_keep_listening_the_screen_asks_only_when_the_pc_was_used_since() {
        for touched in [false, true] {
            let mut there = there();
            assert!(go_on(&mut there, 0, 20 * MINUTE));
            let said = 20 * MINUTE + 5;
            let began = at(said).time.millis();
            there.heard("keep listening", began, at(said + 1).time, at(said + 3));
            assert!(there.asked().is_none());
            let input = if touched { 25 * MINUTE } else { 0 };
            there.screen(true, at(30 * MINUTE));
            assert_eq!(go_on(&mut there, input, 30 * MINUTE + 1), touched);
            // One look was enough, and the 20 minutes are not cut short.
            assert!(touched || !there.wants_to_look(LISTENING, at(40 * MINUTE)));
            assert!(touched || go_on(&mut there, input, 40 * MINUTE + 6));
        }
    }

    #[test]
    fn what_a_restart_finds() {
        let left = |unconfirmed| {
            Some(Unanswered {
                unconfirmed,
                sign: at(100).time,
            })
        };
        let now = at(500);
        let after = |ago, left| {
            let ago = Some(Duration::from_secs(ago));
            StillThere::new(true, left, false, ago, now)
        };
        assert!(!after(300, None).is_gone());
        assert!(after(20 * MINUTE, None).is_gone());
        // Nobody answered before, and the PC was not used since, or was.
        assert!(after(400, left(None)).is_gone());
        assert!(!after(300, left(None)).is_gone());
        // It is known already that nobody was there; a sign clears it.
        let mut gone = after(400, left(None));
        assert_eq!(gone.next_to_remember(), None);
        gone.user(at(501));
        assert_eq!(gone.next_to_remember(), Some(None));
        // Nobody looked, as the PC is locked.
        assert!(StillThere::new(true, left(None), true, None, now).is_gone());
        // The setting was changed meanwhile.
        assert!(!StillThere::new(false, left(None), false, None, now).is_gone());
    }
}
