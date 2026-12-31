//! What the engine must know again after a crash. It is written into the
//! database the moment it changes, as short texts without any words that were
//! said.

use std::time::Duration;

use scribe_ambient_audio::Time;
use scribe_ambient_store::{AmbientStore, GuestChoice, Reason, Result, Uuid};

use crate::{
    questions::Held,
    still_there::{Unanswered, Unconfirmed},
};

const MODE: &str = "mode";
const HEARD_UNTIL: &str = "heard_until";
const GAP: &str = "gap";
const DICTATIONS: &str = "dictations";
const HELD_FOR_CALLS: &str = "held_for_calls";
const UNANSWERED: &str = "unanswered";
const LET_GO: &str = "call_let_go";

/// What the user wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// All-day listening is not used.
    Off,
    On,
    /// Turned off with the key, or for a while.
    Paused {
        until: Option<Time>,
    },
}

/// A stretch without listening that has not ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OpenGap {
    pub reason: Reason,
    pub since: Time,
    /// The last moment the engine knew it still went on.
    pub alive: Time,
}

/// A dictation that is not settled: under way, or being saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Session {
    /// The app's id of the recording.
    pub id: String,
    pub start: Time,
    pub end: Option<Time>,
    /// Whether all-day listening was on at any time during it.
    pub heard: bool,
    /// By the steady clock: when the app last said something about it, and
    /// when it was over. Not remembered.
    pub asked: Duration,
    pub over: Option<Duration>,
}

pub(crate) struct Memory {
    pub mode: Mode,
    /// Everything before this was heard or is in a gap. `None` before
    /// listening was turned on for the first time.
    pub heard_until: Option<Time>,
    pub gap: Option<OpenGap>,
    pub sessions: Vec<Session>,
    /// Stretches held for a call prompt nobody answered, with their ends.
    pub held: Vec<(Time, Option<Time>)>,
    /// Whether anybody was still there was asked, or nobody was.
    pub unanswered: Option<Unanswered>,
    /// The last thing pressed in the guest check. It has a table of its own.
    pub guest: Option<(GuestChoice, Time)>,
    /// See [`save_let_go`].
    pub let_go: Option<(Uuid, Time)>,
}

impl Memory {
    pub fn load(store: &AmbientStore, now: Duration) -> Result<Self> {
        let mode = store.recall(MODE)?;
        let gap = store.recall(GAP)?;
        let sessions = store.recall(DICTATIONS)?.unwrap_or_default();
        let held = store.recall(HELD_FOR_CALLS)?.unwrap_or_default();
        let guest = store.last_guest_check()?;
        let unanswered = store.recall(UNANSWERED)?;
        Ok(Self {
            unanswered: unanswered.and_then(|text| read_unanswered(&text)),
            let_go: let_go(store)?,
            held: held.lines().filter_map(read_held).collect(),
            guest: guest.map(|(choice, at)| (choice, Time(at.timestamp_micros()))),
            mode: mode.map_or(Mode::Off, |text| read_mode(&text)),
            heard_until: store.recall(HEARD_UNTIL)?.and_then(|text| time(&text)),
            gap: gap.and_then(|text| read_gap(&text)),
            sessions: sessions
                .lines()
                .filter_map(|line| read_session(line, now))
                .collect(),
        })
    }
}

pub(crate) fn save_mode(store: &mut AmbientStore, mode: Mode) -> Result<()> {
    let text = match mode {
        Mode::Off => "off".to_string(),
        Mode::On => "on".to_string(),
        Mode::Paused { until: None } => "paused".to_string(),
        Mode::Paused { until: Some(until) } => format!("paused {}", until.0),
    };
    store.remember(MODE, Some(&text))
}

/// What can't be read is a pause: listening never turns itself on.
fn read_mode(text: &str) -> Mode {
    match text {
        "off" => Mode::Off,
        "on" => Mode::On,
        _ => Mode::Paused {
            until: text.strip_prefix("paused ").and_then(time),
        },
    }
}

pub(crate) fn save_heard_until(store: &mut AmbientStore, at: Time) -> Result<()> {
    store.remember(HEARD_UNTIL, Some(&at.0.to_string()))
}

pub(crate) fn save_gap(store: &mut AmbientStore, gap: Option<OpenGap>) -> Result<()> {
    let text = gap.map(|gap| format!("{} {} {}", gap.reason.as_str(), gap.since.0, gap.alive.0));
    store.remember(GAP, text.as_deref())
}

fn read_gap(text: &str) -> Option<OpenGap> {
    let mut parts = text.split(' ');
    let reason = parts.next()?;
    Some(OpenGap {
        reason: *REASONS.iter().find(|known| known.as_str() == reason)?,
        since: time(parts.next()?)?,
        alive: time(parts.next()?)?,
    })
}

const REASONS: [Reason; 11] = [
    Reason::Unplugged,
    Reason::Muted,
    Reason::Asleep,
    Reason::NotRunning,
    Reason::DiskFull,
    Reason::Paused,
    Reason::Locked,
    Reason::NobodyAnswered,
    Reason::Call,
    Reason::Guest,
    Reason::Problem,
];

/// One line each, with the id last, since it is the app's.
pub(crate) fn save_sessions(store: &mut AmbientStore, sessions: &[Session]) -> Result<()> {
    let lines: Vec<String> = sessions
        .iter()
        .map(|session| {
            let end = session.end.map_or("-".to_string(), |end| end.0.to_string());
            let heard = if session.heard { "heard" } else { "off" };
            format!("{} {end} {heard} {}", session.start.0, session.id)
        })
        .collect();
    let text = (!lines.is_empty()).then(|| lines.join("\n"));
    store.remember(DICTATIONS, text.as_deref())
}

fn read_session(line: &str, now: Duration) -> Option<Session> {
    let mut parts = line.splitn(4, ' ');
    let start = time(parts.next()?)?;
    let end = time(parts.next()?);
    let heard = parts.next()? == "heard";
    Some(Session {
        id: parts.next()?.to_string(),
        start,
        end,
        heard,
        asked: now,
        over: end.map(|_| now),
    })
}

pub(crate) fn save_held(store: &mut AmbientStore, held: &[Held]) -> Result<()> {
    let lines: Vec<String> = held
        .iter()
        .map(|held| {
            let until = held
                .until
                .map_or("-".to_string(), |until| until.0.to_string());
            format!("{} {until}", held.since.0)
        })
        .collect();
    let text = (!lines.is_empty()).then(|| lines.join("\n"));
    store.remember(HELD_FOR_CALLS, text.as_deref())
}

fn read_held(line: &str) -> Option<(Time, Option<Time>)> {
    let (since, until) = line.split_once(' ')?;
    Some((time(since)?, time(until)))
}

/// The last sign of the user, and then the stretch that is not on the
/// Timeline yet.
pub(crate) fn save_unanswered(
    store: &mut AmbientStore,
    unanswered: Option<Unanswered>,
) -> Result<()> {
    let text = unanswered.map(|Unanswered { unconfirmed, sign }| {
        let Some(Unconfirmed { from, until }) = unconfirmed else {
            return sign.0.to_string();
        };
        let until = until.map_or("-".to_string(), |until| until.0.to_string());
        format!("{} {} {until}", sign.0, from.0)
    });
    store.remember(UNANSWERED, text.as_deref())
}

fn read_unanswered(text: &str) -> Option<Unanswered> {
    let mut parts = text.split(' ');
    Some(Unanswered {
        sign: time(parts.next()?)?,
        unconfirmed: parts.next().and_then(time).map(|from| Unconfirmed {
            from,
            until: parts.next().and_then(time),
        }),
    })
}

/// The recorded call whose app has let go of the microphone, and since when,
/// as long as nobody said that the call goes on.
pub(crate) fn save_let_go(store: &mut AmbientStore, let_go: Option<(Uuid, Time)>) -> Result<()> {
    let text = let_go.map(|(call, at)| format!("{call} {}", at.0));
    store.remember(LET_GO, text.as_deref())
}

pub(crate) fn let_go(store: &AmbientStore) -> Result<Option<(Uuid, Time)>> {
    Ok(store.recall(LET_GO)?.and_then(|text| read_let_go(&text)))
}

fn read_let_go(text: &str) -> Option<(Uuid, Time)> {
    let (call, at) = text.split_once(' ')?;
    Some((Uuid::try_parse(call).ok()?, time(at)?))
}

fn time(text: &str) -> Option<Time> {
    text.parse().ok().map(Time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_comes_back() {
        let folder = tempfile::tempdir().unwrap();
        let mut store = AmbientStore::open(folder.path()).unwrap();
        let now = Duration::from_secs(5);
        let fresh = Memory::load(&store, now).unwrap();
        assert_eq!((fresh.mode, fresh.heard_until), (Mode::Off, None));
        assert!(fresh.gap.is_none() && fresh.sessions.is_empty());

        for mode in [
            Mode::On,
            Mode::Off,
            Mode::Paused { until: None },
            Mode::Paused {
                until: Some(Time(77)),
            },
        ] {
            save_mode(&mut store, mode).unwrap();
            assert_eq!(Memory::load(&store, now).unwrap().mode, mode);
        }
        for reason in REASONS {
            let gap = Some(OpenGap {
                reason,
                since: Time(5),
                alive: Time(8),
            });
            save_gap(&mut store, gap).unwrap();
            assert_eq!(Memory::load(&store, now).unwrap().gap, gap);
        }
        let session = |id: &str, end: Option<i64>| Session {
            id: id.to_string(),
            start: Time(10),
            end: end.map(Time),
            heard: end.is_some(),
            asked: now,
            over: end.map(|_| now),
        };
        let sessions = [session("one", None), session("two with spaces", Some(20))];
        save_sessions(&mut store, &sessions).unwrap();
        assert_eq!(Memory::load(&store, now).unwrap().sessions, sessions);
        save_sessions(&mut store, &[]).unwrap();
        assert!(Memory::load(&store, now).unwrap().sessions.is_empty());
        let unconfirmed = |until| Unconfirmed {
            from: Time(6),
            until,
        };
        for unconfirmed in [
            None,
            Some(unconfirmed(None)),
            Some(unconfirmed(Some(Time(9)))),
        ] {
            let unanswered = Some(Unanswered {
                unconfirmed,
                sign: Time(5),
            });
            save_unanswered(&mut store, unanswered).unwrap();
            assert_eq!(Memory::load(&store, now).unwrap().unanswered, unanswered);
        }
        save_unanswered(&mut store, None).unwrap();
        assert_eq!(Memory::load(&store, now).unwrap().unanswered, None);
        for left in [Some((Uuid::from_u128(7), Time(12))), None] {
            save_let_go(&mut store, left).unwrap();
            assert_eq!(let_go(&store).unwrap(), left);
        }
    }

    #[test]
    fn what_makes_no_sense_never_turns_listening_on() {
        assert_eq!(read_mode("ON!"), Mode::Paused { until: None });
        assert_eq!(read_mode("paused soon"), Mode::Paused { until: None });
        assert_eq!(read_gap("bored 1 2"), None);
        assert_eq!(read_session("1 2", Duration::ZERO), None);
        assert_eq!(read_held("5 -"), Some((Time(5), None)));
        assert_eq!(read_held("5 9"), Some((Time(5), Some(Time(9)))));
        assert_eq!(read_held("soon -"), None);
        assert_eq!(read_let_go("somebody 5"), None);
    }
}
