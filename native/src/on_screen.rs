//! What the tray, the mark and the card on the screen and the Timeline show of
//! all-day listening and of calls: both in one, because each of them has room
//! for one mark, one line of words, one question and one thing to do.
//!
//! The words come from scribe-core, which tells of the two apart
//! (`ambient::shown` and `ambient::on_calls`): a call is recorded with
//! listening or without it. Here is only which comes first. That is the
//! recorded call, always: a recording never runs unseen.
#![forbid(unsafe_code)]

pub use scribe_core::ambient::on_calls::{Notice, NoticeKind, Recording};
use scribe_core::{
    ambient::{
        on_calls::{self, CallAnswer, CallQuestion, Calls},
        shown,
    },
    events::CoreEvent,
};

/// The small mark (`shown::Mark`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mark {
    #[default]
    None,
    Listening,
    Paused,
    Away,
    Answer,
    Problem,
    /// A red dot: a call is being recorded, both sides of it.
    Recording,
}

impl From<shown::Mark> for Mark {
    fn from(mark: shown::Mark) -> Self {
        match mark {
            shown::Mark::None => Mark::None,
            shown::Mark::Listening => Mark::Listening,
            shown::Mark::Paused => Mark::Paused,
            shown::Mark::Away => Mark::Away,
            shown::Mark::Answer => Mark::Answer,
            shown::Mark::Problem => Mark::Problem,
        }
    }
}

/// What a click on the mark and the first item of the tray menu do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Main {
    /// What listening offers (`Listening::click`).
    Listening(shown::Main),
    /// Ends the recording of the call.
    StopRecording,
    /// There is nothing to do about it but to look.
    OpenTimeline,
}

impl Default for Main {
    fn default() -> Self {
        Main::Listening(shown::Main::default())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shown {
    pub mark: Mark,
    /// The state and its reason: "Paused: Discord is using the microphone".
    pub text: String,
    pub main: Main,
    /// Sound from the room is arriving.
    pub hears: bool,
    /// As `shown::Shown::asks_when_away`.
    pub asks_when_away: bool,
    pub question: Option<Asking>,
    /// As `shown::Shown::just_over`.
    pub just_over: Option<u64>,
    /// The call that is being recorded.
    pub recording: Option<Recording>,
    /// A microphone may be open though nothing is recorded any more.
    pub problem: Option<Notice>,
    /// All-day listening is set up.
    pub is_set_up: bool,
}

impl Shown {
    /// Whether there is a mark and a part of the tray menu. A question about a
    /// call while listening is not set up has neither: nothing is open.
    pub fn has_a_mark(&self) -> bool {
        self.is_set_up || self.recording.is_some() || self.problem.is_some()
    }
}

/// One time a question is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asking {
    /// No other question has it as long as Scribe runs.
    pub number: u64,
    pub question: Question,
}

/// A question in words, and its answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub title: String,
    /// May be empty.
    pub words: String,
    /// In this order.
    pub answers: Vec<Choice>,
    /// A line below them, or empty.
    pub tip: &'static str,
    /// What to say when an answer could not be taken.
    pub failed: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub pick: Pick,
    pub text: &'static str,
    /// What is saved then. Empty for a question that explains nothing.
    pub does: String,
    /// What else is saved that nobody would expect, or empty.
    pub also: &'static str,
}

/// An answer, and who takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// Yes or no to a question of listening (`Listening::answer_asking`).
    Listening(bool),
    /// To a question about a call (`Listening::answer_call`).
    Call(on_calls::Choice),
}

impl Pick {
    /// Both sides of the call are recorded from then on.
    pub fn records(self) -> bool {
        self == Pick::Call(on_calls::Choice::Record)
    }

    /// Scribe goes on with what it did before it asked.
    pub fn goes_on(self) -> bool {
        matches!(
            self,
            Pick::Listening(true) | Pick::Call(on_calls::Choice::GoOn)
        )
    }
}

impl From<&shown::Question> for Question {
    fn from(asked: &shown::Question) -> Self {
        let answer = |yes, text| Choice {
            pick: Pick::Listening(yes),
            text,
            does: String::new(),
            also: "",
        };
        Self {
            title: asked.title.clone(),
            words: asked.words.clone(),
            answers: vec![answer(false, asked.no), answer(true, asked.yes)],
            tip: "",
            failed: "That didn't work. Try again.",
        }
    }
}

impl From<&CallQuestion> for Question {
    fn from(asked: &CallQuestion) -> Self {
        let answer = |one: &CallAnswer| Choice {
            pick: Pick::Call(one.choice),
            text: one.label,
            does: one.saves.clone(),
            also: one.warning.unwrap_or_default(),
        };
        Self {
            title: asked.title.clone(),
            words: asked.words.clone().unwrap_or_default(),
            answers: asked.answers.iter().map(answer).collect(),
            tip: asked.hint.unwrap_or_default(),
            failed: on_calls::NOT_ANSWERED,
        }
    }
}

/// What scribe-core told last of the two. It tells one after the other.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Told {
    /// `None` until listening is set up.
    pub listening: Option<shown::Shown>,
    pub calls: Calls,
}

impl Told {
    /// What there is to show now, if `event` was about either.
    pub fn take_in(&mut self, event: &CoreEvent) -> Option<Option<Shown>> {
        match event {
            CoreEvent::Listening(listening) => self.listening.clone_from(listening),
            CoreEvent::Calls(calls) => self.calls.clone_from(calls),
            _ => return None,
        }
        Some(self.shown())
    }

    pub fn shown(&self) -> Option<Shown> {
        join(self.listening.as_ref(), &self.calls)
    }

    /// As it would be told anew.
    pub fn events(&self) -> [CoreEvent; 2] {
        [
            CoreEvent::Listening(self.listening.clone()),
            CoreEvent::Calls(self.calls.clone()),
        ]
    }
}

/// What there is to show of both. `listening` is `None` until it is set up.
/// `None` when there is nothing at all.
pub fn join(listening: Option<&shown::Shown>, calls: &Calls) -> Option<Shown> {
    if listening.is_none() && *calls == Calls::default() {
        return None;
    }
    let mut joined = listening.map_or_else(Shown::default, |now| Shown {
        mark: now.mark.into(),
        text: now.text.clone(),
        main: Main::Listening(now.main),
        hears: now.hears,
        asks_when_away: now.asks_when_away,
        question: now.question.as_ref().map(|asked| Asking {
            number: asked.number,
            question: (&asked.question).into(),
        }),
        just_over: now.just_over,
        is_set_up: true,
        ..Shown::default()
    });
    if let Some(asked) = &calls.question {
        joined.question = Some(Asking {
            number: asked.number,
            question: asked.into(),
        });
    }
    if let Some(words) = calls.problem {
        joined.mark = Mark::Problem;
        joined.text = words.into();
        joined.main = Main::OpenTimeline;
        joined.problem = Some(Notice {
            kind: NoticeKind::NotStopped,
            title: "The microphone may still be open".into(),
            words: words.into(),
            button: "OK",
        });
    }
    if let Some(recording) = &calls.recording {
        joined.mark = Mark::Recording;
        joined.text.clone_from(&recording.text);
        joined.main = Main::StopRecording;
        joined.recording = Some(recording.clone());
    }
    Some(joined)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::made_up;

    fn on_screen(name: &str) -> Shown {
        made_up::listening(name).expect("a state").shown
    }

    #[test]
    fn nothing_is_shown_before_anything_is_turned_on() {
        assert_eq!(join(None, &Calls::default()), None);
    }

    #[test]
    fn the_recorded_call_comes_first() {
        let shown = on_screen("recording");
        assert_eq!(shown.mark, Mark::Recording);
        assert_eq!(shown.main, Main::StopRecording);
        assert_eq!(shown.text, "Recording Discord since 7:32 PM");
        assert!(shown.has_a_mark());
        // Another app is asked about meanwhile: the mark stays red, and that
        // card never offers to record.
        let shown = on_screen("recording-second");
        assert_eq!(shown.mark, Mark::Recording);
        let question = shown.question.expect("a question").question;
        assert!(question.answers.iter().all(|one| !one.pick.records()));
        assert_eq!(
            question.words,
            "The recording of Discord waits until you answer."
        );
    }

    #[test]
    fn a_question_while_listening_is_off_has_no_mark() {
        let shown = on_screen("call-alone");
        assert!(!shown.has_a_mark() && !shown.is_set_up);
        let answers = shown.question.expect("a question").question.answers;
        let texts: Vec<_> = answers.iter().map(|one| one.text).collect();
        assert_eq!(texts, ["Yes, record this call", "Not this call"]);
    }

    /// In an app that can't record calls everything is as it was.
    #[test]
    fn without_recording_a_call_is_asked_about_as_ever() {
        let shown = on_screen("call");
        assert_eq!(shown.mark, Mark::Answer);
        let question = shown.question.expect("a question").question;
        assert_eq!(question.words, "Scribe doesn't listen until you answer.");
        let picks: Vec<_> = question.answers.iter().map(|one| one.pick).collect();
        assert_eq!(picks, [Pick::Listening(false), Pick::Listening(true)]);
    }

    #[test]
    fn a_microphone_that_may_be_open_is_shown_without_listening() {
        let calls = Calls {
            problem: Some("Your microphone may still be on."),
            ..Calls::default()
        };
        let shown = join(None, &calls).expect("something");
        assert_eq!(
            (shown.mark, shown.main),
            (Mark::Problem, Main::OpenTimeline)
        );
        assert!(shown.has_a_mark());
    }
}
