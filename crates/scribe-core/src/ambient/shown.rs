//! What all-day listening is doing, as one mark, one line of words and one
//! thing to do about it. **The only place that turns the engine's state into
//! those**: the tray icon, its tooltip and menu, the mark on the screen and
//! the Timeline say the same because they all ask here.
//!
//! A shell doesn't ask: [`super::watch`] sends it a [`Shown`] whenever it is
//! another one.

use scribe_ambient::{audio::Reason, audio::Time, About, Away, Problem, Status};
use serde::Serialize;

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
}

/// What is known when somebody looks.
#[derive(Debug, Clone, Copy)]
pub struct Known<'a> {
    pub status: Status,
    /// The question that waits, if any.
    pub asked: Option<&'a About>,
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
    let (mark, text, main) = match (known.asked, known.status) {
        // It promises nothing about the microphone, so it comes first.
        (_, Status::Problem(Problem::Stuck)) => (
            Mark::Problem,
            "Listening doesn't answer: restart Scribe to be sure it's off".into(),
            Main::Pause,
        ),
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
        // Asked with the microphone open. One that hears nothing or can't
        // save says that instead, below.
        (Some(About::StillThere { .. }), Status::Listening) => (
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
            asked: asked.as_ref(),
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
        assert_eq!(look(stuck, Some(About::Guest), &[]).mark, Mark::Problem);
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
                apps: &[],
                since: None,
                asks_when_away: false,
            };
            assert_eq!(shown(&known, |_| unreachable!()).text, text);
        }
    }
}
