//! What all-day listening is doing, as one mark, one line of words and one
//! thing to do about it, and what it asks. **The only place that turns the
//! engine's state into those**: the tray icon, its tooltip and menu, the mark
//! and the question on the screen and the Timeline say the same because they
//! all ask here.
//!
//! A shell doesn't ask: [`super::watch`] sends it a [`Shown`] whenever it is
//! another one.

use std::time::Duration;

use scribe_ambient::{audio::Reason, audio::Time, About, Answer, Away, Problem, Status};
use serde::Serialize;

/// Listening goes on for this long while it asks whether anybody is still
/// there ([`About::StillThere`]).
const ANSWER_WITHIN: Duration = Duration::from_secs(2 * 60);

/// The small mark. One for each thing it can mean: that the user paused, that
/// nobody is there, that a question waits and that something is wrong never
/// look the same.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Mark {
    /// Off, or not open yet.
    #[default]
    None,
    /// A blue dot: the microphone is open.
    Listening,
    /// Two bars: the user stopped it, or chose to pause for a call.
    Paused,
    /// A hollow ring: the PC is locked or slept, or nobody answered.
    Away,
    /// A question mark: Scribe asked something and waits with the microphone
    /// closed, or, while it asks whether anybody is still there, soon will.
    Answer,
    /// An exclamation mark: it should listen and can't.
    Problem,
}

/// What a click on the mark and the first item of the tray menu do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Main {
    #[default]
    TurnOn,
    Pause,
    Resume,
    /// Only the user can go on from here, and the Timeline has the question.
    Answer,
    /// Scribe asks whether anybody is still there: yes. The microphone is open
    /// meanwhile, so a click must not turn it off.
    KeepListening,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    pub mark: Mark,
    /// The state and its reason: "Paused: Discord is using the microphone".
    pub text: String,
    pub main: Main,
    /// Sound from the room is arriving.
    pub hears: bool,
    /// Scribe asks "Are you still here?", so there is something for "Don't
    /// ask if I'm still here" to turn off.
    pub asks_when_away: bool,
    /// What Scribe asks right now, for the card on the screen. A guest check
    /// that was put away is not asked, though it still waits.
    pub question: Option<Asking>,
    /// The number of an "Are you still here?" that is over because the PC was
    /// touched (or the two words were said), while listening goes on. `None`
    /// again once the user answered in Scribe or anything else changed. The
    /// hand that touched the mouse may be on its way to a button.
    pub just_over: Option<u64>,
}

/// Why there is no engine although all-day listening is set up
/// ([`super::StartState`]). There is no [`Shown`] then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CannotStart {
    /// The file Scribe ships is missing or can't be read.
    VoiceDetector,
    /// Windows doesn't say who has the microphone, so a call would be
    /// listened to.
    MicrophoneList,
    /// Its own files can't be opened, for one.
    Other,
}

impl CannotStart {
    pub fn text(self) -> &'static str {
        match self {
            CannotStart::VoiceDetector => {
                "Listening couldn't start: its voice detector can't be read"
            }
            CannotStart::MicrophoneList => {
                "Listening couldn't start: Windows' microphone list is missing"
            }
            CannotStart::Other => "Listening couldn't start: something went wrong",
        }
    }

    /// What the user can do about it.
    pub fn help(self) -> &'static str {
        match self {
            CannotStart::VoiceDetector => {
                "Try again. If that doesn't help, install Scribe again: one of its files is missing or damaged."
            }
            CannotStart::MicrophoneList => {
                "Without that list Scribe can't tell when a call starts. Try again. If that doesn't help, restart your PC."
            }
            CannotStart::Other => "Try again. If that doesn't help, restart Scribe.",
        }
    }
}

/// One time a question is asked. An answer names it
/// ([`super::Listening::answer_asking`]), so that one given late never
/// answers the next question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Asking {
    /// No other question has it as long as Scribe runs.
    pub number: u64,
    pub question: Question,
}

/// A question in words, and its two answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub title: String,
    pub words: String,
    pub no: &'static str,
    pub yes: &'static str,
}

/// `about` as Scribe asks it since `since`. `clock` as for [`shown`].
pub fn question(about: &About, since: Time, clock: impl Fn(Time) -> String) -> Question {
    match about {
        About::Guest => Question {
            title: "Is everyone all right with recording?".into(),
            words: "\"This computer can record what we say and turn it into text. \
                    Is that all right with you?\""
                .into(),
            no: "Stay paused",
            yes: "Everyone said yes",
        },
        About::Call { app } => Question {
            title: super::on_calls::title(app),
            words: "Scribe doesn't listen until you answer.".into(),
            no: "Pause for this call",
            yes: "Yes, keep listening",
        },
        About::StillThere { by_voice } => Question {
            title: "Are you still here?".into(),
            words: format!(
                "{} the mouse or keyboard. Scribe pauses at {} if nobody answers.",
                if *by_voice {
                    "Say \"keep listening\", or touch"
                } else {
                    "Touch"
                },
                clock(Time(since.0 + ANSWER_WITHIN.as_micros() as i64))
            ),
            no: "Pause now",
            yes: "Keep listening",
        },
    }
}

/// What the button for `yes` answers. `None` for "Pause now": that pauses, and
/// the click alone has said that somebody is there.
pub fn answer(about: &About, yes: bool) -> Option<Answer> {
    match (about, yes) {
        (About::Guest, true) => Some(Answer::EveryoneSaidYes),
        (About::Guest, false) => Some(Answer::StayPaused),
        (About::Call { .. }, true) => Some(Answer::KeepListening),
        (About::Call { .. }, false) => Some(Answer::PauseForThisCall),
        (About::StillThere { .. }, true) => Some(Answer::StillHere),
        (About::StillThere { .. }, false) => None,
    }
}

/// The question that waits.
#[derive(Debug, Clone, Copy)]
pub struct Asked<'a> {
    pub number: u64,
    pub about: &'a About,
    pub since: Time,
}

impl Asked<'_> {
    /// "Are you still here?" is asked with the microphone open. One that hears
    /// nothing or can't save says that instead, and once nobody answered it is
    /// over. Listening that hangs promises nothing about the microphone, so
    /// that comes before any question.
    fn is_asked_in(&self, status: Status) -> bool {
        match self.about {
            About::StillThere { .. } => status == Status::Listening,
            _ => status != Status::Problem(Problem::Stuck),
        }
    }
}

/// Whether listening waits for that answer. Off or paused it doesn't hear the
/// call anyway: then the call is asked about only to record it
/// ([`super::on_calls`]).
pub(super) fn is_for_listening(about: &About, status: Status) -> bool {
    let rests = matches!(status, Status::Off | Status::Paused { .. });
    !(rests && matches!(about, About::Call { .. }))
}

/// What is known when somebody looks.
#[derive(Debug, Clone, Copy)]
pub struct Known<'a> {
    pub status: Status,
    pub asked: Option<Asked<'a>>,
    /// As [`Shown::just_over`], if that is what the status allows.
    pub just_over: Option<u64>,
    /// The other apps that have the microphone open, as the user calls them.
    pub apps: &'a [String],
    /// Since when it is like this, if that is known.
    pub since: Option<Time>,
    pub asks_when_away: bool,
}

/// `clock` writes a time as the user reads it: "2:50 PM".
pub fn shown(known: &Known<'_>, clock: impl Fn(Time) -> String) -> Shown {
    let at = |before: &str| match known.since {
        Some(since) => format!(" {before} {}", clock(since)),
        None => String::new(),
    };
    let asked = known.asked.filter(|asked| asked.is_asked_in(known.status));
    let (mark, text, main) = match (asked.map(|asked| asked.about), known.status) {
        (Some(About::Guest), _) => (
            Mark::Answer,
            "Needs your answer: paused for a guest".into(),
            Main::Answer,
        ),
        (Some(About::Call { app }), _) => (
            Mark::Answer,
            format!("Needs your answer: {app} is using the microphone"),
            Main::Answer,
        ),
        (Some(About::StillThere { .. }), _) => (
            Mark::Answer,
            "Needs your answer: are you still here?".into(),
            Main::KeepListening,
        ),
        (_, Status::Off) => (Mark::None, "Listening is off".into(), Main::TurnOn),
        (_, Status::Starting) => (Mark::None, "Starting to listen".into(), Main::Pause),
        (_, Status::Listening) => (
            Mark::Listening,
            format!("Listening{}", at("since")),
            Main::Pause,
        ),
        (_, Status::Paused { until: None }) => (
            Mark::Paused,
            format!("Paused: you paused it{}", at("at")),
            Main::Resume,
        ),
        (_, Status::Paused { until: Some(until) }) => (
            Mark::Paused,
            format!("Paused: you paused it until {}", clock(until)),
            Main::Resume,
        ),
        // The user chose to pause for the call, or it began a moment ago and
        // Scribe is about to ask.
        (_, Status::Away(Away::Call)) => (
            Mark::Paused,
            match known.apps {
                [app] => format!("Paused: {app} is using the microphone"),
                [] => "Paused: another app is using the microphone".into(),
                _ => "Paused: other apps are using the microphone".into(),
            },
            Main::Resume,
        ),
        // Its question was put away: a guest check only ends with an answer.
        (_, Status::Away(Away::Guest)) => (
            Mark::Answer,
            "Needs your answer: paused for a guest".into(),
            Main::Answer,
        ),
        (_, Status::Away(Away::Locked)) => (
            Mark::Away,
            format!("Away: PC locked{}", at("since")),
            Main::Pause,
        ),
        (_, Status::Away(Away::NobodyAnswered)) => (
            Mark::Away,
            format!("Away: nobody answered{}", at("at")),
            Main::Pause,
        ),
        (_, Status::Problem(Problem::NotHearing(Reason::Asleep))) => {
            (Mark::Away, "Away: the PC was asleep".into(), Main::Pause)
        }
        (_, Status::Problem(problem)) => (Mark::Problem, problem_text(problem).into(), Main::Pause),
    };
    Shown {
        mark,
        text,
        main,
        hears: hears(known.status),
        asks_when_away: known.asks_when_away,
        question: asked.map(|asked| Asking {
            number: asked.number,
            question: question(asked.about, asked.since, clock),
        }),
        just_over: known
            .just_over
            .filter(|_| asked.is_none() && known.status == Status::Listening),
    }
}

/// Whether sound from the room is arriving.
pub(super) fn hears(status: Status) -> bool {
    matches!(
        status,
        Status::Listening | Status::Problem(Problem::NotSaved)
    )
}

fn problem_text(problem: Problem) -> &'static str {
    match problem {
        Problem::NotHearing(Reason::NoMicrophone) => "Not listening: no microphone works",
        Problem::NotHearing(Reason::Muted) => "Hearing nothing: your microphone is muted",
        Problem::NotHearing(Reason::DiskFull) => "Not listening: your drive is full",
        Problem::NotHearing(_) => "Hearing nothing: no sound comes from your microphone",
        Problem::NotSaved => "Listening, but new text can't be saved right now",
        Problem::Died => "Listening stopped: Scribe starts it again within a minute",
        Problem::Stuck => "Listening doesn't answer: restart Scribe to be sure it's off",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NINE: Time = Time(9);
    const TEN: Time = Time(10);

    fn look(status: Status, asked: Option<About>, apps: &[&str]) -> Shown {
        let apps: Vec<String> = apps.iter().map(|app| app.to_string()).collect();
        let known = Known {
            status,
            asked: asked.as_ref().map(|about| Asked {
                number: 7,
                about,
                since: NINE,
            }),
            just_over: Some(6),
            apps: &apps,
            since: Some(NINE),
            asks_when_away: false,
        };
        shown(&known, |time| format!("{}:00 AM", time.0))
    }

    /// Every state the engine can be in, as it is shown.
    #[test]
    fn every_state_has_its_mark_its_words_and_its_button() {
        let call = |app: &str| Some(About::Call { app: app.into() });
        let still_there = || Some(About::StillThere { by_voice: true });
        let paused = |until| Status::Paused { until };
        let silent = |reason| Status::Problem(Problem::NotHearing(reason));
        let call_away = Status::Away(Away::Call);
        let guest_away = Status::Away(Away::Guest);
        #[rustfmt::skip]
        let table = [
            (look(Status::Off, None, &[]), Mark::None, "Listening is off", Main::TurnOn),
            (look(Status::Starting, None, &[]), Mark::None, "Starting to listen", Main::Pause),
            (look(Status::Listening, None, &[]), Mark::Listening, "Listening since 9:00 AM", Main::Pause),
            (look(Status::Listening, still_there(), &[]), Mark::Answer, "Needs your answer: are you still here?", Main::KeepListening),
            // Nobody answered, and the question is not taken back yet.
            (look(Status::Away(Away::NobodyAnswered), still_there(), &[]), Mark::Away, "Away: nobody answered at 9:00 AM", Main::Pause),
            (look(silent(Reason::Muted), still_there(), &[]), Mark::Problem, "Hearing nothing: your microphone is muted", Main::Pause),
            (look(paused(None), None, &[]), Mark::Paused, "Paused: you paused it at 9:00 AM", Main::Resume),
            (look(paused(Some(TEN)), None, &[]), Mark::Paused, "Paused: you paused it until 10:00 AM", Main::Resume),
            (look(call_away, None, &["Discord"]), Mark::Paused, "Paused: Discord is using the microphone", Main::Resume),
            (look(call_away, None, &["Discord", "Zoom"]), Mark::Paused, "Paused: other apps are using the microphone", Main::Resume),
            (look(call_away, None, &[]), Mark::Paused, "Paused: another app is using the microphone", Main::Resume),
            (look(call_away, call("Discord"), &["Discord"]), Mark::Answer, "Needs your answer: Discord is using the microphone", Main::Answer),
            (look(guest_away, Some(About::Guest), &[]), Mark::Answer, "Needs your answer: paused for a guest", Main::Answer),
            (look(guest_away, None, &[]), Mark::Answer, "Needs your answer: paused for a guest", Main::Answer),
            (look(Status::Away(Away::Locked), None, &[]), Mark::Away, "Away: PC locked since 9:00 AM", Main::Pause),
            (look(Status::Away(Away::NobodyAnswered), None, &[]), Mark::Away, "Away: nobody answered at 9:00 AM", Main::Pause),
            (look(silent(Reason::Asleep), None, &[]), Mark::Away, "Away: the PC was asleep", Main::Pause),
            (look(silent(Reason::NoMicrophone), None, &[]), Mark::Problem, "Not listening: no microphone works", Main::Pause),
            (look(silent(Reason::Muted), None, &[]), Mark::Problem, "Hearing nothing: your microphone is muted", Main::Pause),
            (look(silent(Reason::NoSound), None, &[]), Mark::Problem, "Hearing nothing: no sound comes from your microphone", Main::Pause),
            (look(silent(Reason::DiskFull), None, &[]), Mark::Problem, "Not listening: your drive is full", Main::Pause),
            (look(Status::Problem(Problem::NotSaved), None, &[]), Mark::Problem, "Listening, but new text can't be saved right now", Main::Pause),
            (look(Status::Problem(Problem::Died), None, &[]), Mark::Problem, "Listening stopped: Scribe starts it again within a minute", Main::Pause),
            (look(Status::Problem(Problem::Stuck), None, &[]), Mark::Problem, "Listening doesn't answer: restart Scribe to be sure it's off", Main::Pause),
        ];
        for (shown, mark, text, main) in table {
            assert_eq!(
                (shown.mark, shown.text.as_str(), shown.main),
                (mark, text, main)
            );
            // A tooltip holds 127 characters, with the app's name before it.
            assert!(text.len() <= 90, "too long for the tooltip: {text}");
        }
    }

    /// Whatever is asked, a microphone that may be open is never shown as
    /// closed.
    #[test]
    fn a_question_does_not_hide_that_listening_hangs() {
        let stuck = Status::Problem(Problem::Stuck);
        let shown = look(stuck, Some(About::Guest), &[]);
        assert_eq!((shown.mark, shown.question), (Mark::Problem, None));
    }

    /// The words of the three questions, and what each button answers.
    #[test]
    fn each_question_has_its_words_and_its_two_answers() {
        let call = About::Call {
            app: "Discord".into(),
        };
        let still_there = |by_voice| About::StillThere { by_voice };
        #[rustfmt::skip]
        let table = [
            (
                About::Guest,
                "Is everyone all right with recording?",
                "\"This computer can record what we say and turn it into text. Is that all right with you?\"",
                ("Stay paused", Some(Answer::StayPaused)),
                ("Everyone said yes", Some(Answer::EveryoneSaidYes)),
            ),
            (
                call,
                "Call in Discord. Has everyone agreed to be recorded?",
                "Scribe doesn't listen until you answer.",
                ("Pause for this call", Some(Answer::PauseForThisCall)),
                ("Yes, keep listening", Some(Answer::KeepListening)),
            ),
            (
                still_there(true),
                "Are you still here?",
                "Say \"keep listening\", or touch the mouse or keyboard. Scribe pauses at minute 7 if nobody answers.",
                ("Pause now", None),
                ("Keep listening", Some(Answer::StillHere)),
            ),
            (
                still_there(false),
                "Are you still here?",
                "Touch the mouse or keyboard. Scribe pauses at minute 7 if nobody answers.",
                ("Pause now", None),
                ("Keep listening", Some(Answer::StillHere)),
            ),
        ];
        let minute = |time: Time| format!("minute {}", time.0 / 60_000_000);
        for (about, title, words, no, yes) in table {
            let asked = question(&about, Time(5 * 60_000_000), minute);
            assert_eq!((asked.title.as_str(), asked.words.as_str()), (title, words));
            assert_eq!((asked.no, answer(&about, false)), no);
            assert_eq!((asked.yes, answer(&about, true)), yes);
        }
    }

    /// The card comes with the question and goes with it.
    #[test]
    fn a_question_is_asked_only_while_an_answer_counts() {
        let asks = |status, about| look(status, about, &[]).question.map(|asked| asked.number);
        let still_there = || Some(About::StillThere { by_voice: true });
        let guest = Status::Away(Away::Guest);
        assert_eq!(asks(guest, Some(About::Guest)), Some(7));
        assert_eq!(asks(guest, None), None, "it was put away");
        assert_eq!(asks(Status::Listening, still_there()), Some(7));
        assert_eq!(
            asks(Status::Away(Away::NobodyAnswered), still_there()),
            None
        );
        let muted = Status::Problem(Problem::NotHearing(Reason::Muted));
        assert_eq!(asks(muted, still_there()), None);
    }

    /// Only while there is something "Pause now" could still pause.
    #[test]
    fn a_question_is_just_over_only_while_listening_goes_on() {
        let over = |status, about| look(status, about, &[]).just_over;
        let still_there = Some(About::StillThere { by_voice: true });
        assert_eq!(over(Status::Listening, None), Some(6));
        assert_eq!(over(Status::Listening, still_there), None);
        for status in [
            Status::Off,
            Status::Starting,
            Status::Paused { until: None },
            Status::Away(Away::Locked),
            Status::Problem(Problem::Died),
        ] {
            assert_eq!(over(status, None), None, "{status:?}");
        }
    }

    #[test]
    fn it_hears_only_when_sound_arrives() {
        for (status, hears) in [
            (Status::Listening, true),
            (Status::Problem(Problem::NotSaved), true),
            (Status::Starting, false),
            (Status::Off, false),
            (Status::Paused { until: None }, false),
            (Status::Away(Away::Locked), false),
            (
                Status::Problem(Problem::NotHearing(Reason::NoMicrophone)),
                false,
            ),
        ] {
            assert_eq!(look(status, None, &[]).hears, hears, "{status:?}");
        }
    }

    /// Without a time the words stand by themselves.
    #[test]
    fn an_unknown_time_is_left_out() {
        for (status, text) in [
            (Status::Listening, "Listening"),
            (Status::Paused { until: None }, "Paused: you paused it"),
            (Status::Away(Away::Locked), "Away: PC locked"),
        ] {
            let known = Known {
                status,
                asked: None,
                just_over: None,
                apps: &[],
                since: None,
                asks_when_away: false,
            };
            assert_eq!(shown(&known, |_| unreachable!()).text, text);
        }
    }
}
