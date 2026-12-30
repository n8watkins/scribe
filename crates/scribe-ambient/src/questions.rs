//! The two questions that keep the microphone closed until somebody answers:
//! is everyone here all right with it, and is everyone on this call.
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

use std::time::Duration;

use scribe_ambient_audio::{Now, Time};
use scribe_ambient_store::GuestChoice;

/// An app has the microphone for this long before anybody is asked. A guess.
const ASK_AFTER: Duration = Duration::from_secs(3);
/// An app that let go of the microphone may take it again for this long. A
/// guess as well. Listening comes back after it.
const SAME_CALL: Duration = Duration::from_secs(3);
/// The app is known to have opened the microphone after the last look at who
/// has it, give or take this. So a wrong clock never costs a whole day.
const SINCE_LAST_LOOK: Duration = Duration::from_secs(60);

/// One time a question was asked. An answer names it, so that one given late
/// never answers the next question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct QuestionId(u64);

/// What is asked now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub id: QuestionId,
    pub about: About,
    /// When "Someone's here" was pressed, or the app opened the microphone.
    pub since: Time,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    /// Whether everyone in the room said yes.
    Guest,
    /// Whether everyone on the call in this app agreed.
    Call { app: String },
}

/// What can be clicked. The first two answer [`About::Guest`], the others
/// [`About::Call`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    EveryoneSaidYes,
    StayPaused,
    KeepListening,
    /// Also after a yes, as long as the call goes on.
    PauseForThisCall,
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
    gone: Option<Duration>,
    agreed: Option<bool>,
}

/// What was heard between an app opening the microphone and listening
/// closing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Held {
    pub since: Time,
    /// `None` as long as the microphone may be open.
    pub until: Option<Time>,
    pub fate: Fate,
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
    held: Vec<Held>,
    /// The user has listening on.
    on: bool,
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
        now: Time,
    ) -> Self {
        let mut questions = Self {
            last_id: 0,
            guest: None,
            pressed: Vec::new(),
            calls: Vec::new(),
            held: held
                .into_iter()
                .map(|(since, until)| Held {
                    since,
                    until: Some(until.unwrap_or(now).max(since)),
                    fate: Fate::Erase,
                    written: true,
                    holds: true,
                })
                .collect(),
            on: false,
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

    /// An app has the microphone, or had it a moment ago, and not everyone
    /// agreed.
    pub fn call_waits(&self) -> bool {
        self.calls.iter().any(|call| call.agreed != Some(true))
    }

    /// The guest check goes first: a call can wait for it.
    pub fn asked(&self) -> Option<Question> {
        if let Some(guest) = &self.guest {
            return guest.asking.then_some(Question {
                id: guest.id,
                about: About::Guest,
                since: guest.since,
            });
        }
        let mut calls = self.calls.iter().filter(|_| self.on);
        let call = calls.find(|call| call.asking && call.agreed.is_none())?;
        Some(Question {
            id: call.id,
            about: About::Call {
                app: call.name.clone(),
            },
            since: call.since,
        })
    }

    /// Whether what was said then, in milliseconds, is held for a call.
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
        self.judge();
    }

    /// Listening is turned off for good, so nobody has to be asked. The check
    /// still waits, and the key asks again.
    pub fn put_guest_away(&mut self) {
        if let Some(guest) = &mut self.guest {
            guest.asking = false;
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

    /// Whether it answered anything.
    pub fn answer(&mut self, question: QuestionId, answer: Answer, now: Time) -> bool {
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
                }
            }
            Answer::KeepListening | Answer::PauseForThisCall => {
                let yes = answer == Answer::KeepListening;
                if yes && self.asked().is_none_or(|asked| asked.id != question) {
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
            }
        }
        self.judge();
        true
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
                call.gone.get_or_insert(now.steady);
            }
        }
        let known = self.calls.len();
        let earliest = Time(self.looked.0 - SINCE_LAST_LOOK.as_micros() as i64);
        for user in users {
            if let Some(call) = self.calls.iter_mut().find(|call| call.app == user.app) {
                call.gone = None;
                call.name.clone_from(&user.name);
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

    /// Time went by. Whether a call ended.
    pub fn tick(&mut self, now: Duration) -> bool {
        let ended = self.drop_ended(now);
        for call in &mut self.calls {
            let long = now.saturating_sub(call.noticed) >= ASK_AFTER;
            call.asking |= call.gone.is_none() && long;
        }
        ended
    }

    fn drop_ended(&mut self, now: Duration) -> bool {
        let is_over = |call: &Call| {
            call.gone
                .is_some_and(|gone| now.saturating_sub(gone) >= SAME_CALL)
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
    pub fn may_open(&mut self) -> bool {
        let may = !self.guest_waits() && !self.call_waits();
        self.open |= may;
        may
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Listening has closed the microphone.
    pub fn closed(&mut self, now: Time) {
        self.open = false;
        for held in self.held.iter_mut().filter(|held| held.until.is_none()) {
            held.until = Some(now.max(held.since));
            held.written = false;
        }
    }

    /// An app has the microphone since then: what was heard since is held, if
    /// anything was.
    fn hold(&mut self, since: Time) {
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
                written: false,
                holds: false,
            });
        }
    }

    pub fn set_on(&mut self, on: bool) {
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
        } else if !self.call_waits() {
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

    fn listening() -> Questions {
        let mut questions = Questions::new(None, Vec::new(), at(0).time);
        questions.set_on(true);
        assert!(questions.may_open());
        questions
    }

    fn app_asked(questions: &Questions) -> Option<String> {
        questions.asked().map(|question| match question.about {
            About::Call { app } => app,
            About::Guest => "a guest".into(),
        })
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
            assert!(calls.answer(id, answer, at(14).time));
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
            assert!(!calls.answer(id, Answer::KeepListening, at(57).time));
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
        assert!(calls.answer(first, Answer::KeepListening, at(21).time));
        assert!(calls.call_waits());
        assert_eq!(app_asked(&calls).unwrap(), "B");
        assert_eq!(fates(&calls), [Fate::Waits]);
        let second = calls.asked().unwrap().id;
        assert!(calls.answer(second, Answer::KeepListening, at(22).time));
        assert!(!calls.call_waits());
        assert_eq!(fates(&calls), [Fate::Keep]);
        // A no is possible after a yes, and there is nothing left to erase.
        assert!(calls.answer(first, Answer::PauseForThisCall, at(23).time));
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
        let mut calls = Questions::new(None, Vec::new(), at(0).time);
        calls.set_on(true);
        calls.microphone_users(&[user("a", 10)], at(10));
        assert!(calls.held.is_empty() && !calls.may_open());
        calls.tick(at(13).steady);
        // Off or paused, nobody is asked. Turned on again, a no is no answer.
        let first = calls.asked().unwrap().id;
        calls.set_on(false);
        assert_eq!(calls.asked(), None);
        assert!(!calls.answer(first, Answer::KeepListening, at(14).time));
        calls.set_on(true);
        assert!(calls.answer(first, Answer::PauseForThisCall, at(15).time));
        assert_eq!(calls.asked(), None);
        calls.turned_on();
        let again = calls.asked().unwrap().id;
        assert_ne!(again, first);
        assert!(calls.answer(again, Answer::KeepListening, at(16).time));
        assert!(calls.may_open());
    }

    #[test]
    fn what_a_crash_left_is_erased() {
        let left = vec![(at(5).time, None), (at(1).time, Some(at(2).time))];
        let questions = Questions::new(None, left, at(9).time);
        assert_eq!(fates(&questions), [Fate::Erase, Fate::Erase]);
        assert_eq!(questions.held[0].until, Some(at(9).time));
        assert!(questions.held_to_write().is_none());
        let ms = |seconds| at(seconds).time.millis();
        assert!(questions.holds(ms(8), ms(10)) && !questions.holds(ms(2), ms(5)));
    }

    #[test]
    fn a_yes_for_one_guest_is_none_for_the_next() {
        let mut questions = listening();
        questions.someone_is_here(at(1).time);
        let first = questions.asked().unwrap();
        assert_eq!((first.about, first.since), (About::Guest, at(1).time));
        questions.someone_is_here(at(5).time);
        assert!(!questions.answer(first.id, Answer::EveryoneSaidYes, at(6).time));
        assert!(!questions.answer(first.id, Answer::KeepListening, at(6).time));
        assert!(questions.guest_waits());
        let second = questions.asked().unwrap().id;
        assert!(questions.answer(second, Answer::StayPaused, at(7).time));
        assert_eq!(questions.asked(), None);
        // The button that was put away is no answer any more.
        assert!(!questions.answer(second, Answer::EveryoneSaidYes, at(8).time));
        assert!(questions.bring_guest_back());
        let back = questions.asked().unwrap().id;
        assert!(questions.answer(back, Answer::EveryoneSaidYes, at(9).time));
        assert!(!questions.guest_waits() && !questions.bring_guest_back());
        let pressed: Vec<_> = questions.pressed.iter().map(|(what, _)| *what).collect();
        use GuestChoice::*;
        assert_eq!(
            pressed,
            [SomeoneIsHere, SomeoneIsHere, StayPaused, EveryoneSaidYes]
        );
    }
}
