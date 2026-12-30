//! Tells the shell what all-day listening is doing, whenever that is
//! something else ([`CoreEvent::Listening`]).
//!
//! The engine has no word for "my state changed". So "ambient-shown" looks
//! ([`Look::again`]) after everything Scribe asks of the engine and tells it,
//! and once a second on the engine's own beat (`App::may_listen`) for what it
//! does by itself: a question that comes up, a pause that is over. No timer of
//! its own, and as long as nothing changes the shell hears nothing.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, Weak,
    },
    thread::{self, JoinHandle},
};

use chrono::{DateTime, Local, Utc};
use crossbeam_channel::{bounded, Receiver, Sender};
use scribe_ambient::{audio::Time, About, MicrophoneUser, Running, Status};

use super::{
    lock,
    shown::{hears, shown, Known, Shown},
};
use crate::{events::CoreEvent, host::Host};

/// The names of the other apps that have the microphone open.
type Apps = Arc<Mutex<Vec<String>>>;

/// Has the state looked at again. Never waits, and may be called with
/// anything locked.
#[derive(Clone)]
pub(super) struct Look {
    again: Sender<()>,
    apps: Apps,
    asks_when_away: Arc<AtomicBool>,
}

impl Look {
    pub fn again(&self) {
        // One that already waits sees this change too.
        let _ = self.again.try_send(());
    }

    /// These apps have the microphone now. Which they are goes to the user's
    /// screen and into no log.
    pub fn microphone_users(&self, users: &[MicrophoneUser]) {
        *lock(&self.apps) = users.iter().map(|user| user.name.clone()).collect();
        self.again();
    }

    /// The setting: whether it asks if anybody is still there.
    pub fn asks_when_away(&self, asks: bool) {
        self.asks_when_away.store(asks, Ordering::SeqCst);
        self.again();
    }
}

/// What will look, once there is an engine.
pub(super) struct Eyes {
    todo: Receiver<()>,
    apps: Apps,
    asks_when_away: Arc<AtomicBool>,
}

pub(super) fn look(asks_when_away: bool) -> (Look, Eyes) {
    let (again, todo) = bounded(1);
    let apps = Apps::default();
    let asks_when_away = Arc::new(AtomicBool::new(asks_when_away));
    let look = Look {
        again,
        apps: Arc::clone(&apps),
        asks_when_away: Arc::clone(&asks_when_away),
    };
    let eyes = Eyes {
        todo,
        apps,
        asks_when_away,
    };
    (look, eyes)
}

impl Eyes {
    /// Tells `host` until the engine is gone and somebody looks once more.
    /// Holds nothing open meanwhile.
    pub fn watch(
        self,
        engine: &Arc<Running>,
        set_up: Arc<AtomicBool>,
        host: Arc<dyn Host>,
    ) -> std::io::Result<JoinHandle<()>> {
        let engine = Arc::downgrade(engine);
        thread::Builder::new()
            .name("ambient-shown".into())
            .spawn(move || {
                let mut told = Told::default();
                loop {
                    let seen = self.see(&engine, &set_up);
                    let gone = seen.is_none() && engine.strong_count() == 0;
                    if let Some(next) = told.next(seen, now()) {
                        host.emit(CoreEvent::Listening(next));
                    }
                    if gone || self.todo.recv().is_err() {
                        break;
                    }
                }
            })
    }

    /// `None` when it is not set up any more, or closed.
    fn see(&self, engine: &Weak<Running>, set_up: &AtomicBool) -> Option<Seen> {
        if !set_up.load(Ordering::SeqCst) {
            return None;
        }
        let engine = engine.upgrade()?;
        // Neither of them waits for anything the engine is doing.
        let (status, question) = (engine.status(), engine.question());
        Some(Seen {
            status,
            asked: question.map(|question| question.about),
            apps: lock(&self.apps).clone(),
            asks_when_away: self.asks_when_away.load(Ordering::SeqCst),
        })
    }
}

fn now() -> Time {
    Time(Utc::now().timestamp_micros())
}

/// "2:50 PM", where the PC is now.
fn clock(at: Time) -> String {
    let at = DateTime::from_timestamp_micros(at.0).unwrap_or_default();
    at.with_timezone(&Local).format("%-I:%M %p").to_string()
}

#[derive(Debug, Clone, PartialEq)]
struct Seen {
    status: Status,
    asked: Option<About>,
    apps: Vec<String>,
    asks_when_away: bool,
}

/// What was told last, and since when it is so.
#[derive(Default)]
struct Told {
    seen: Option<Seen>,
    shown: Option<Shown>,
    since: Option<Time>,
    hears_since: Option<Time>,
}

impl Told {
    /// What to tell, if it is not what was told last.
    fn next(&mut self, seen: Option<Seen>, now: Time) -> Option<Option<Shown>> {
        if seen == self.seen {
            return None;
        }
        let shown = seen.as_ref().map(|seen| {
            let same = |last: &Seen| (last.status, &last.asked) == (seen.status, &seen.asked);
            if !self.seen.as_ref().is_some_and(same) {
                self.since = Some(now);
            }
            // The microphone stays open through a hiccup of the database.
            self.hears_since = match hears(seen.status) {
                true => self.hears_since.or(Some(now)),
                false => None,
            };
            let known = Known {
                status: seen.status,
                asked: seen.asked.as_ref(),
                apps: &seen.apps,
                since: self.hears_since.or(self.since),
                asks_when_away: seen.asks_when_away,
            };
            shown(&known, clock)
        });
        self.seen = seen;
        if shown == self.shown {
            return None;
        }
        self.shown.clone_from(&shown);
        Some(shown)
    }
}

#[cfg(test)]
mod tests {
    use scribe_ambient::{Away, Problem};

    use super::*;
    use crate::ambient::shown::Mark;

    fn seen(status: Status) -> Option<Seen> {
        Some(Seen {
            status,
            asked: None,
            apps: Vec::new(),
            asks_when_away: false,
        })
    }

    fn at(minute: i64) -> Time {
        Time((29_000_000 + minute) * 60_000_000)
    }

    fn text(told: &mut Told, status: Status, minute: i64) -> Option<String> {
        told.next(seen(status), at(minute))
            .map(|shown| shown.expect("it is set up").text)
    }

    #[test]
    fn it_tells_only_what_is_new() {
        let mut told = Told::default();
        assert_eq!(told.next(None, at(0)), None, "it never was set up");
        let listening = format!("Listening since {}", clock(at(1)));
        assert_eq!(text(&mut told, Status::Listening, 1), Some(listening));
        assert_eq!(text(&mut told, Status::Listening, 2), None);
        let paused = Status::Paused { until: None };
        let words = format!("Paused: you paused it at {}", clock(at(3)));
        assert_eq!(text(&mut told, paused, 3), Some(words));
        assert_eq!(told.next(None, at(4)), Some(None), "it is closed");
        assert_eq!(told.next(None, at(5)), None);
    }

    /// Another app beside the first changes the words only where they name
    /// one, and never the time.
    #[test]
    fn apps_count_only_while_they_are_named() {
        let mut told = Told::default();
        told.next(seen(Status::Listening), at(1));
        let with = |status, apps: &[&str]| {
            let apps = apps.iter().map(|app| app.to_string()).collect();
            Some(Seen {
                apps,
                ..seen(status).unwrap()
            })
        };
        assert_eq!(told.next(with(Status::Listening, &["Zoom"]), at(2)), None);
        let away = Status::Away(Away::Call);
        let shown = told.next(with(away, &["Zoom"]), at(3)).unwrap().unwrap();
        assert_eq!(shown.text, "Paused: Zoom is using the microphone");
        let both = told.next(with(away, &["Zoom", "Discord"]), at(4));
        let text = both.unwrap().unwrap().text;
        assert_eq!(text, "Paused: other apps are using the microphone");
    }

    #[test]
    fn a_hiccup_of_the_database_does_not_restart_the_clock() {
        let mut told = Told::default();
        let listening = format!("Listening since {}", clock(at(1)));
        assert_eq!(
            text(&mut told, Status::Listening, 1).as_deref(),
            Some(&*listening)
        );
        let problem = told.next(seen(Status::Problem(Problem::NotSaved)), at(2));
        assert_eq!(problem.unwrap().unwrap().mark, Mark::Problem);
        assert_eq!(text(&mut told, Status::Listening, 3), Some(listening));
    }
}
