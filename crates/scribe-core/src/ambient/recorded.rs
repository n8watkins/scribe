//! A call that is being recorded, in words: what is saved of it, and what the
//! user should know while it goes on. **The only place that turns the
//! engine's [`RecordedCall`] into those**, as [`super::shown`] does for
//! listening, which hands them out ([`super::shown::Shown::recording`]).

use scribe_ambient::{
    audio::{call_sound::Captures, Reason, ServiceError, Time},
    store::Uuid,
    Heard, RecordedCall,
};
use serde::Serialize;

/// A call that is being recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recording {
    /// Stop names it, so that a late click never ends the next call.
    pub id: Uuid,
    pub app: String,
    /// The moment of the yes, in microseconds since 1970. How long ago that is
    /// counts the shell: it is no news.
    pub since: i64,
    /// Sound of one side or both is being saved right now.
    pub hears: bool,
    /// Both sides are closed until another app is answered for ([`waits`]).
    pub waits: bool,
    /// What is being saved: "Saving your microphone and Discord's sound."
    pub saves: String,
    /// What the user should know, the most urgent first.
    pub warnings: Vec<Warning>,
}

/// Something about a recording the user should know. The recording goes on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Warning {
    pub about: Concern,
    pub title: String,
    pub words: String,
    pub button: &'static str,
}

/// What a [`Warning`] is about. No two of a call are about the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Concern {
    /// Its app let go of the microphone. The button says that the call goes on
    /// ([`super::Listening::still_on_the_call`]); every other one only puts
    /// the card away.
    StillOn,
    /// Nothing of it can be written down.
    NotSaved,
    /// Another app has the microphone and nobody agreed to that.
    Waits,
    /// Neither side is heard.
    BothSides,
    MySide,
    TheirSide,
    /// Everything the PC plays is recorded, which is more than was asked.
    Everything,
    /// The app plays nothing. It may be a false alarm.
    NoSound,
    /// The recording was stopped and may go on all the same ([`not_stopped`]).
    NotStopped,
}

/// What is known beside [`RecordedCall`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Beside<'a> {
    /// Its app is a browser, so its other tabs are recorded too.
    pub browser: bool,
    /// The other apps that have the microphone open.
    pub others: &'a [String],
    /// One of them is asked about right now, which says that it waits.
    pub asks: bool,
}

/// `clock` writes a time as the user reads it: "2:50 PM".
pub fn recording(
    call: &RecordedCall,
    beside: Beside<'_>,
    clock: impl Fn(Time) -> String,
) -> Recording {
    Recording {
        id: call.id,
        app: call.app.clone(),
        since: call.since.0,
        hears: is_heard(call.me) || is_heard(call.them),
        waits: waits(call),
        saves: saves(call, beside.browser),
        warnings: warnings(call, beside, clock),
    }
}

/// What to say when "Stop" could not close both sides of a call in `app`
/// ([`super::Listening::stop_recording`]).
pub fn not_stopped(app: &str) -> Warning {
    Warning {
        about: Concern::NotStopped,
        title: "The microphone may still be open".into(),
        words: format!(
            "Scribe could not end the recording of {app} properly. Quit Scribe from its tray icon \
             to be sure that nothing is recorded."
        ),
        button: "OK",
    }
}

/// Another app took the microphone, so both sides are closed until somebody
/// says that everyone on that call agrees too, or it lets go.
pub fn waits(call: &RecordedCall) -> bool {
    let waits = |side| {
        matches!(
            side,
            Heard::No {
                reason: Reason::Away,
                ..
            }
        )
    };
    waits(call.me) || waits(call.them)
}

fn is_heard(side: Heard) -> bool {
    side == Heard::Yes
}

fn is_missing(side: Heard) -> bool {
    matches!(side, Heard::No { .. } | Heard::Broken(_))
}

fn saves(call: &RecordedCall, browser: bool) -> String {
    let app = &call.app;
    let theirs = match call.captures {
        Some(Captures::Everything) => "everything this PC plays".to_string(),
        _ if browser => format!("{app}'s sound with all its tabs"),
        _ => format!("{app}'s sound"),
    };
    let what = match (is_missing(call.me), is_missing(call.them)) {
        (true, true) => return "Nothing is being saved right now.".into(),
        (true, false) => format!("only {theirs}"),
        (false, true) => "only your microphone".into(),
        (false, false) => format!("your microphone and {theirs}"),
    };
    format!("Saving {what}. The room is not listened to.")
}

fn warnings(
    call: &RecordedCall,
    beside: Beside<'_>,
    clock: impl Fn(Time) -> String,
) -> Vec<Warning> {
    let app = &call.app;
    let mut warnings = Vec::new();
    let mut warn = |about, title: String, words: String| {
        warnings.push(Warning {
            about,
            title,
            words,
            button: match about {
                Concern::StillOn => "Still on the call",
                _ => "OK",
            },
        });
    };
    if let Some(let_go) = call.let_go {
        let (since, ends) = (clock(let_go.since), clock(let_go.ends));
        warn(
            Concern::StillOn,
            "Still on the call?".into(),
            format!(
                "{app} stopped using your microphone at {since}. If you don't answer, the \
                 recording ends at {ends} and keeps only what came before {since}."
            ),
        );
    }
    if call.not_saved {
        warn(
            Concern::NotSaved,
            "The text can't be saved right now".into(),
            "Scribe's database can't be written to. The sound of the call is saved, and Scribe \
             keeps trying to save the rest."
                .into(),
        );
    }
    if waits(call) {
        if !beside.asks {
            let who = match beside.others {
                [other] => format!("{other} is"),
                _ => "Another app is".into(),
            };
            warn(
                Concern::Waits,
                "The recording waits".into(),
                format!(
                    "{who} using the microphone, and nobody said yes to recording that. Nothing \
                     is saved until it stops."
                ),
            );
        }
        // Neither side is open, so that is all there is to say of them.
        return warnings;
    }
    let (me, them) = (is_missing(call.me), is_missing(call.them));
    let mine = || what_is_wrong_with_me(call.me, &clock);
    let theirs = || what_is_wrong_with_them(call.them, app, &clock);
    match (me, them) {
        (true, true) => warn(
            Concern::BothSides,
            "Neither side is being recorded".into(),
            format!("{} {}", mine(), theirs()),
        ),
        (true, false) => warn(
            Concern::MySide,
            "Your side is not being recorded".into(),
            format!("{} Their side is still being recorded.", mine()),
        ),
        (false, true) => warn(
            Concern::TheirSide,
            "Their side is not being recorded".into(),
            format!("{} Your side is still being recorded.", theirs()),
        ),
        (false, false) => {}
    }
    if call.captures == Some(Captures::Everything) && !them {
        warn(
            Concern::Everything,
            "Everything this PC plays is recorded".into(),
            format!(
                "Windows can't record {app} by itself here. Music, other apps and notification \
                 sounds are saved too."
            ),
        );
    }
    if call.them_is_silent && !them {
        warn(
            Concern::NoSound,
            format!("No sound from {app}"),
            "Nothing has come from it for a minute. If the others are talking, only your side is \
             being recorded."
                .into(),
        );
    }
    warnings
}

/// A side that is [`Heard::Broken`] is not tried again.
fn what_is_wrong_with_me(me: Heard, clock: impl Fn(Time) -> String) -> String {
    match me {
        Heard::No { reason, since } => {
            let since = clock(since);
            match reason {
                Reason::NoMicrophone => {
                    format!("No microphone has worked since {since}. Scribe keeps trying.")
                }
                Reason::Muted => format!("Your microphone has been muted since {since}."),
                Reason::NoSound => {
                    format!("No sound has come from your microphone since {since}.")
                }
                Reason::Asleep => "The PC was asleep.".into(),
                _ => format!("Your microphone stopped at {since}. Scribe keeps trying."),
            }
        }
        Heard::Broken(ServiceError::Stuck) => "Your microphone doesn't answer and may still be \
             open. Scribe doesn't try again during this call."
            .into(),
        _ => "Something went wrong with your microphone. Scribe doesn't try again during this \
              call."
            .into(),
    }
}

fn what_is_wrong_with_them(them: Heard, app: &str, clock: impl Fn(Time) -> String) -> String {
    match them {
        Heard::No {
            reason: Reason::Asleep,
            ..
        } => "The PC was asleep.".into(),
        Heard::No { since, .. } => format!(
            "Scribe has not been able to record {app}'s sound since {}. It keeps trying.",
            clock(since)
        ),
        _ => format!(
            "Something went wrong with {app}'s sound. Scribe doesn't try again during this call."
        ),
    }
}

#[cfg(test)]
mod tests {
    use scribe_ambient::LetGo;

    use super::*;

    fn call() -> RecordedCall {
        RecordedCall {
            id: Uuid::nil(),
            app: "Discord".into(),
            since: Time(7),
            captures: Some(Captures::App),
            me: Heard::Yes,
            them: Heard::Yes,
            them_is_silent: false,
            let_go: None,
            not_saved: false,
        }
    }

    fn no(reason: Reason) -> Heard {
        Heard::No {
            reason,
            since: Time(8),
        }
    }

    fn told(call: &RecordedCall, beside: Beside<'_>) -> Recording {
        recording(call, beside, |time| format!("{}:00 PM", time.0))
    }

    fn told_of(change: impl FnOnce(&mut RecordedCall)) -> Recording {
        let mut call = call();
        change(&mut call);
        told(&call, Beside::default())
    }

    fn concerns(recording: &Recording) -> Vec<Concern> {
        recording.warnings.iter().map(|one| one.about).collect()
    }

    #[test]
    fn it_says_what_is_saved_and_nothing_more() {
        let browser = Beside {
            browser: true,
            ..Beside::default()
        };
        assert_eq!(
            told(&call(), Beside::default()).saves,
            "Saving your microphone and Discord's sound. The room is not listened to."
        );
        assert_eq!(
            told(&call(), browser).saves,
            "Saving your microphone and Discord's sound with all its tabs. The room is not \
             listened to."
        );
        let broken = Heard::Broken(ServiceError::Gone);
        #[rustfmt::skip]
        let table = [
            (told_of(|call| call.captures = Some(Captures::Everything)), true, "Saving your microphone and everything this PC plays. The room is not listened to."),
            (told_of(|call| call.me = no(Reason::NoMicrophone)), true, "Saving only Discord's sound. The room is not listened to."),
            (told_of(|call| call.them = broken), true, "Saving only your microphone. The room is not listened to."),
            (told_of(|call| (call.me, call.them) = (no(Reason::Away), no(Reason::Away))), false, "Nothing is being saved right now."),
            (told_of(|call| (call.me, call.them) = (broken, no(Reason::NoMicrophone))), false, "Nothing is being saved right now."),
        ];
        for (told, hears, saves) in table {
            assert_eq!((told.hears, told.saves.as_str()), (hears, saves));
        }
    }

    #[test]
    fn a_recording_that_is_as_it_should_be_warns_of_nothing() {
        assert_eq!(told(&call(), Beside::default()).warnings, []);
        let starts = told_of(|call| {
            (call.me, call.them) = (Heard::Starting, Heard::Starting);
            call.captures = None;
        });
        assert_eq!((starts.hears, starts.warnings), (false, Vec::new()));
    }

    /// Every warning by itself, with its words and its button.
    #[test]
    fn each_warning_has_its_words() {
        let let_go = LetGo {
            since: Time(8),
            ends: Time(9),
        };
        let gone = Heard::Broken(ServiceError::Gone);
        let stuck = Heard::Broken(ServiceError::Stuck);
        #[rustfmt::skip]
        let table = [
            (told_of(|call| call.them_is_silent = true), Concern::NoSound, "No sound from Discord", "Nothing has come from it for a minute. If the others are talking, only your side is being recorded."),
            (told_of(|call| call.let_go = Some(let_go)), Concern::StillOn, "Still on the call?", "Discord stopped using your microphone at 8:00 PM. If you don't answer, the recording ends at 9:00 PM and keeps only what came before 8:00 PM."),
            (told_of(|call| call.me = no(Reason::NoMicrophone)), Concern::MySide, "Your side is not being recorded", "No microphone has worked since 8:00 PM. Scribe keeps trying. Their side is still being recorded."),
            (told_of(|call| call.me = no(Reason::Muted)), Concern::MySide, "Your side is not being recorded", "Your microphone has been muted since 8:00 PM. Their side is still being recorded."),
            (told_of(|call| call.me = gone), Concern::MySide, "Your side is not being recorded", "Something went wrong with your microphone. Scribe doesn't try again during this call. Their side is still being recorded."),
            (told_of(|call| call.me = stuck), Concern::MySide, "Your side is not being recorded", "Your microphone doesn't answer and may still be open. Scribe doesn't try again during this call. Their side is still being recorded."),
            (told_of(|call| call.them = no(Reason::NoMicrophone)), Concern::TheirSide, "Their side is not being recorded", "Scribe has not been able to record Discord's sound since 8:00 PM. It keeps trying. Your side is still being recorded."),
            (told_of(|call| call.them = gone), Concern::TheirSide, "Their side is not being recorded", "Something went wrong with Discord's sound. Scribe doesn't try again during this call. Your side is still being recorded."),
            (told_of(|call| (call.me, call.them) = (no(Reason::NoMicrophone), gone)), Concern::BothSides, "Neither side is being recorded", "No microphone has worked since 8:00 PM. Scribe keeps trying. Something went wrong with Discord's sound. Scribe doesn't try again during this call."),
            (told_of(|call| call.captures = Some(Captures::Everything)), Concern::Everything, "Everything this PC plays is recorded", "Windows can't record Discord by itself here. Music, other apps and notification sounds are saved too."),
            (told_of(|call| call.not_saved = true), Concern::NotSaved, "The text can't be saved right now", "Scribe's database can't be written to. The sound of the call is saved, and Scribe keeps trying to save the rest."),
        ];
        for (told, about, title, words) in table {
            let [warning] = &told.warnings[..] else {
                panic!("{about:?}: {:?}", told.warnings);
            };
            assert_eq!(warning.about, about);
            assert_eq!(
                (warning.title.as_str(), warning.words.as_str()),
                (title, words)
            );
            let button = match about {
                Concern::StillOn => "Still on the call",
                _ => "OK",
            };
            assert_eq!(warning.button, button);
        }
    }

    /// A side that is not tried again is never said to be.
    #[test]
    fn a_broken_side_does_not_keep_trying() {
        for error in [ServiceError::Gone, ServiceError::Stuck] {
            let told = told_of(|call| {
                (call.me, call.them) = (Heard::Broken(error), Heard::Broken(error));
            });
            assert!(!told.warnings[0].words.contains("keeps trying"));
        }
    }

    #[test]
    fn the_most_urgent_comes_first() {
        let told = told_of(|call| {
            call.let_go = Some(LetGo {
                since: Time(8),
                ends: Time(9),
            });
            call.not_saved = true;
            call.captures = Some(Captures::Everything);
            call.them_is_silent = true;
            call.me = no(Reason::NoMicrophone);
        });
        assert_eq!(
            concerns(&told),
            [
                Concern::StillOn,
                Concern::NotSaved,
                Concern::MySide,
                Concern::Everything,
                Concern::NoSound
            ]
        );
    }

    /// The question about the other app says it already.
    #[test]
    fn another_app_makes_it_wait_and_is_named_once() {
        let mut call = call();
        (call.me, call.them) = (no(Reason::Away), no(Reason::Away));
        call.them_is_silent = true;
        assert!(waits(&call));
        let zoom = ["Zoom".to_string()];
        let both = ["Zoom".to_string(), "Teams".to_string()];
        let beside = |others, asks| Beside {
            others,
            asks,
            ..Beside::default()
        };
        assert_eq!(told(&call, beside(&zoom, true)).warnings, []);
        let waits = told(&call, beside(&zoom, false));
        assert_eq!(concerns(&waits), [Concern::Waits]);
        assert_eq!(
            waits.warnings[0].words,
            "Zoom is using the microphone, and nobody said yes to recording that. Nothing is \
             saved until it stops."
        );
        let many = told(&call, beside(&both, false));
        assert!(many.warnings[0].words.starts_with("Another app is using"));
    }
}
