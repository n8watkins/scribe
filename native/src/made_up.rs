//! What all-day listening may be doing, made up: for the proofs, the pictures
//! and the tests, by the name they give it. Nothing listens and nothing is
//! recorded. The words come from scribe-core, as for a real one.

use chrono::{DateTime, TimeZone, Utc};
use scribe_core::ambient::{
    pages::{
        About, Away, Heard, LetGo, Problem, RecordedCall, Status,
        audio::{Reason, ServiceError, Time, call_sound::Captures},
        store::Uuid,
    },
    shown::{self, Asked, Call, Known, Shown, User, shown},
};

use crate::pages::history::model::Zone;
use crate::pages::timeline::model::{clock, hours_west, of_time};

/// The recorded call.
pub const CALL: Uuid = Uuid::from_u128(0x0ca11);

/// How listening is doing.
pub struct State {
    pub status: Status,
    pub about: Option<About>,
    /// The question's.
    pub since: Time,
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
    DateTime::from_timestamp_micros(recorded_since().0 + (12 * 60 + 4) * 1_000_000)
        .expect("a time")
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
        "recording" => {}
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
/// listening is off.
pub fn listening(name: &str) -> Option<State> {
    let recorded = recorded(name);
    let call = |app: &str| (Status::Away(Away::Call), Some(About::Call { app: app.into() }));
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
    let app = |name: &str| User {
        name: name.into(),
        is_browser: name == "Chrome",
        is_known: true,
    };
    let apps: Vec<User> = match (&recorded, &about, status) {
        (Some(call), _, _) if name == "recording-second" || name == "recording-waits" => {
            vec![app(&call.app), app("Zoom")]
        }
        (Some(call), _, _) => vec![app(&call.app)],
        (_, Some(About::Call { app: name }), _) => vec![app(name)],
        (_, _, Status::Away(Away::Call)) => vec![app("Discord")],
        _ => Vec::new(),
    };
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
        records_calls: recorded.is_some() || matches!(name, "call-records" | "call-browser"),
        recording: recorded.as_ref(),
    };
    let zone = Zone::Fixed(hours_west(8));
    let words = |at| clock(of_time(at, zone));
    let mut shown = shown(&known, words);
    if name == "call-alone"
        && let (Some(about), Some(asking)) = (&about, &mut shown.question)
    {
        let call = Call {
            can_be_recorded: true,
            ..Call::default()
        };
        asking.question = shown::question(about, since, call, words);
    }
    Some(State {
        status,
        about,
        since,
        shown,
        recorded,
    })
}
