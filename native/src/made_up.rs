//! What all-day listening may be doing, made up: for the proofs, the pictures
//! and the tests, by the name they give it. Nothing listens and nothing is
//! recorded. The words come from scribe-core, as for a real one.

use chrono::{DateTime, TimeZone, Utc};
use scribe_core::ambient::{
    on_calls::{self, calls},
    pages::{
        About, Answer, Away, Heard, LetGo, Problem, RecordedCall, Status,
        audio::{Reason, ServiceError, Time, call_sound::Captures},
        store::Uuid,
    },
    shown::{Asked, Known, shown},
};

use crate::on_screen::{Shown, Told};
use crate::pages::history::model::Zone;
use crate::pages::timeline::model::{clock, hours_west, of_time};

/// The recorded call.
pub const CALL: Uuid = Uuid::from_u128(0x0ca11);

/// How listening is doing.
pub struct State {
    /// `None` while listening is not set up.
    pub status: Option<Status>,
    pub about: Option<About>,
    /// The question's.
    pub since: Time,
    /// As scribe-core tells it.
    pub told: Told,
    pub shown: Shown,
    /// The call that is being recorded.
    pub recorded: Option<RecordedCall>,
}

/// A time of day on December 28, 2026, eight hours behind UTC.
fn at(hour: u32, minute: u32) -> Time {
    let at = hours_west(8)
        .with_ymd_and_hms(2026, 12, 28, hour, minute, 0)
        .single()
        .expect("a time");
    Time(at.timestamp_micros())
}

/// The moment of the yes to the recorded call: 7:32 PM.
pub fn recorded_since() -> Time {
    at(19, 32)
}

/// Twelve minutes and four seconds into the recorded call.
pub fn during_the_call() -> DateTime<Utc> {
    DateTime::from_timestamp_micros(recorded_since().0 + (12 * 60 + 4) * 1_000_000).expect("a time")
}

/// The recorded call, in the state of this name.
fn recorded(name: &str) -> Option<RecordedCall> {
    let mut call = RecordedCall {
        id: CALL,
        app: "Discord".into(),
        since: recorded_since(),
        captures: Some(Captures::App),
        me: Heard::Yes,
        them: Heard::Yes,
        them_is_silent: false,
        let_go: None,
        not_saved: false,
    };
    let no = |reason| Heard::No {
        reason,
        since: at(19, 43),
    };
    match name {
        "recording" | "recording-alone" => {}
        "recording-starts" => {
            (call.me, call.them) = (Heard::Starting, Heard::Starting);
            call.captures = None;
        }
        "recording-browser" => call.app = "Chrome".into(),
        "recording-silent" => call.them_is_silent = true,
        "recording-still-on" => {
            call.let_go = Some(LetGo {
                since: at(20, 14),
                ends: at(20, 17),
            });
        }
        "recording-my-side" => call.me = no(Reason::NoMicrophone),
        "recording-my-side-broken" => call.me = Heard::Broken(ServiceError::Stuck),
        "recording-their-side" => call.them = no(Reason::NoMicrophone),
        "recording-their-side-broken" => call.them = Heard::Broken(ServiceError::Gone),
        "recording-both-sides" => {
            (call.me, call.them) = (no(Reason::NoMicrophone), no(Reason::NoMicrophone));
        }
        "recording-everything" => call.captures = Some(Captures::Everything),
        "recording-not-saved" => call.not_saved = true,
        // Another app took the microphone: asked about, and after "Pause".
        "recording-second" | "recording-waits" => {
            (call.me, call.them) = (no(Reason::Away), no(Reason::Away));
        }
        _ => return None,
    }
    Some(call)
}

/// How listening is doing, by its name. It listens since 2:50 PM, or does
/// something else since 3:05 PM, or records a call since 7:32 PM.
///
/// `call-records`, `call-browser` and `call-alone` are the question about a
/// call that can be recorded: in an app, in a browser, and while all-day
/// listening is off. `recording-alone` is a call recorded like that.
pub fn listening(name: &str) -> Option<State> {
    let recorded = recorded(name);
    let call = |app: &str| {
        (
            Status::Away(Away::Call),
            Some(About::Call { app: app.into() }),
        )
    };
    let (status, about) = match name {
        "listening" | "behind" => (Status::Listening, None),
        "paused" => (Status::Paused { until: None }, None),
        "paused-until" => {
            let until = Some(at(15, 21));
            (Status::Paused { until }, None)
        }
        "locked" => (Status::Away(Away::Locked), None),
        "nobody" => (Status::Away(Away::NobodyAnswered), None),
        "call-paused" => (Status::Away(Away::Call), None),
        "call" | "call-records" | "call-alone" => call("Discord"),
        "call-browser" => call("Chrome"),
        "guest" => (Status::Away(Away::Guest), Some(About::Guest)),
        // Its question was put away.
        "guest-later" => (Status::Away(Away::Guest), None),
        "still-here" => (
            Status::Listening,
            Some(About::StillThere { by_voice: true }),
        ),
        "no-microphone" => (
            Status::Problem(Problem::NotHearing(Reason::NoMicrophone)),
            None,
        ),
        // It hung while a guest check waited.
        "stuck" => (Status::Problem(Problem::Stuck), Some(About::Guest)),
        "off" => (Status::Off, None),
        "recording-second" => call("Zoom"),
        _ if recorded.is_some() => (Status::Away(Away::Call), None),
        _ => return None,
    };
    let since = match &recorded {
        Some(_) => at(19, 43),
        None => at(15, 5),
    };
    let app = |about: &Option<About>| match about {
        Some(About::Call { app }) => Some(app.clone()),
        _ => None,
    };
    let apps: Vec<String> = match (&recorded, status) {
        (Some(call), _) if name == "recording-second" || name == "recording-waits" => {
            vec![call.app.clone(), "Zoom".into()]
        }
        (Some(call), _) => vec![call.app.clone()],
        (None, Status::Away(Away::Call)) => vec![app(&about).unwrap_or("Discord".into())],
        _ => Vec::new(),
    };
    let zone = Zone::Fixed(hours_west(8));
    let words = |at| clock(of_time(at, zone));
    let is_set_up = !name.ends_with("-alone");
    let listening = is_set_up.then(|| {
        let known = Known {
            status,
            asked: about.as_ref().map(|about| Asked {
                number: 1,
                about,
                since,
            }),
            just_over: None,
            apps: &apps,
            since: Some(match status {
                Status::Listening => at(14, 50),
                _ => since,
            }),
            asks_when_away: false,
        };
        shown(&known, words)
    });
    // `call` alone is a call in a Scribe that can't record it.
    let asks = app(&about).filter(|_| name != "call");
    let answers: &[Answer] = match (&recorded, is_set_up) {
        (Some(_), _) => &[Answer::KeepListening, Answer::PauseForThisCall],
        (None, true) => &[
            Answer::RecordThisCall,
            Answer::KeepListening,
            Answer::PauseForThisCall,
        ],
        (None, false) => &[Answer::RecordThisCall, Answer::PauseForThisCall],
    };
    let known = on_calls::Known {
        asked: asks.as_ref().map(|app| on_calls::Asked {
            number: 1,
            app,
            answers,
        }),
        in_browser: asks.as_deref() == Some("Chrome"),
        others: &apps,
        recording: recorded.as_ref(),
        listens: is_set_up,
        is_stuck: false,
    };
    let mut told = Told {
        listening,
        calls: calls(&known, words),
    };
    if let (Some(listening), Some(_)) = (&mut told.listening, &told.calls.question) {
        // One question has one card.
        listening.question = None;
    }
    Some(State {
        status: is_set_up.then_some(status),
        about,
        since,
        shown: told.shown()?,
        told,
        recorded,
    })
}
