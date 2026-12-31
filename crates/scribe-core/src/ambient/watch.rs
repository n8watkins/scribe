//! Tells the shell what all-day listening is doing, whenever that is
//! something else ([`CoreEvent::Listening`]).
//!
//! The engine has no word for "my state changed". So "ambient-shown" looks
//! ([`Look::again`]) after everything Scribe asks of the engine and tells it,
//! and once a second on the engine's own beat (`App::may_listen`) for what it
//! does by itself: a question that comes up, a pause that is over. No timer of
//! its own, and as long as nothing changes the shell hears nothing.
//!
//! The Timeline looks when it wants to ([`Look::now`]) and gets the same.

use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
    thread::{self, JoinHandle},
};

use chrono::{DateTime, Local, Utc};
use crossbeam_channel::{bounded, Receiver, Sender};
use scribe_ambient::{audio::Time, store::Reason, MicrophoneUser, Question, Running, Status};

use super::{
    lock,
    shown::{self, hears, shown, Shown},
};
use crate::{events::CoreEvent, host::Host};

/// What is known beside the engine, and what was seen last.
struct Known {
    /// The names of the other apps that have the microphone open.
    apps: Mutex<Vec<String>>,
    asks_when_away: AtomicBool,
    told: Mutex<Told>,
}

impl Known {
    /// `None` when it is not set up any more, or closed. Neither question to
    /// the engine waits for anything it is doing.
    fn see(&self, engine: Option<&Running>, set_up: &AtomicBool) -> Option<Seen> {
        let engine = engine.filter(|_| set_up.load(Ordering::SeqCst))?;
        Some(Seen {
            status: engine.status(),
            asked: engine.question(),
            apps: lock(&self.apps).clone(),
            asks_when_away: self.asks_when_away.load(Ordering::SeqCst),
        })
    }
}

/// Has the state looked at again. Never waits, and may be called with
/// anything locked.
#[derive(Clone)]
pub(super) struct Look {
    again: Sender<()>,
    known: Arc<Known>,
}

impl Look {
    pub fn again(&self) {
        // One that already waits sees this change too.
        let _ = self.again.try_send(());
    }

    /// These apps have the microphone now. Which they are goes to the user's
    /// screen and into no log.
    pub fn microphone_users(&self, users: &[MicrophoneUser]) {
        *lock(&self.known.apps) = users.iter().map(|user| user.name.clone()).collect();
        self.again();
    }

    /// The setting: whether it asks if anybody is still there.
    pub fn asks_when_away(&self, asks: bool) {
        self.known.asks_when_away.store(asks, Ordering::SeqCst);
        self.again();
    }

    /// `engine` was just opened. A pause goes on while Scribe is closed, and
    /// is told with the time the user made it. Reads the database.
    pub fn opened(&self, engine: &Running) {
        match engine.read_day(Local::now().date_naive()) {
            Ok(day) => {
                let paused = day.open.filter(|open| open.reason == Reason::Paused);
                lock(&self.known.told).paused_before =
                    paused.map(|open| Time(open.since.timestamp_micros()));
            }
            Err(error) => log::warn!("Since when all-day listening is paused: {error}"),
        }
    }

    /// What there is to show now. The shell hears of it too, if it is news.
    pub fn now(&self, engine: Option<&Running>, set_up: &AtomicBool) -> Option<Shown> {
        let mut told = lock(&self.known.told);
        let shown = told.look(self.known.see(engine, set_up), now());
        if shown != told.told {
            self.again();
        }
        shown
    }

    /// The question that was shown with this number, if none was seen after
    /// it. It may be over by now.
    pub fn asked(&self, number: u64) -> Option<Question> {
        let told = lock(&self.known.told);
        let (last, question) = told.asked.as_ref()?;
        (*last == number).then(|| question.clone())
    }
}

/// What will look, once there is an engine.
pub(super) struct Eyes {
    todo: Receiver<()>,
    known: Arc<Known>,
}

pub(super) fn look(asks_when_away: bool) -> (Look, Eyes) {
    let (again, todo) = bounded(1);
    let known = Arc::new(Known {
        apps: Mutex::default(),
        asks_when_away: AtomicBool::new(asks_when_away),
        told: Mutex::default(),
    });
    let look = Look {
        again,
        known: Arc::clone(&known),
    };
    (look, Eyes { todo, known })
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
            .spawn(move || loop {
                let (next, gone) = self.see(&engine, &set_up);
                if let Some(next) = next {
                    host.emit(CoreEvent::Listening(next));
                }
                if gone || self.todo.recv().is_err() {
                    break;
                }
            })
    }

    /// What to tell, if it is news, and whether the engine is gone.
    fn see(&self, engine: &Weak<Running>, set_up: &AtomicBool) -> (Option<Option<Shown>>, bool) {
        let engine = engine.upgrade();
        let mut told = lock(&self.known.told);
        let seen = self.known.see(engine.as_deref(), set_up);
        (told.next(seen, now()), engine.is_none())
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
    asked: Option<Question>,
    apps: Vec<String>,
    asks_when_away: bool,
}

/// For a question that is seen for the first time. The engine's own ids begin
/// again each time it is opened, and a late answer must not meet another
/// question.
fn new_number() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

/// What was seen last and since when it is so, and what was told last.
#[derive(Default)]
struct Told {
    seen: Option<Seen>,
    shown: Option<Shown>,
    /// The last question that was seen, by its number. It stays when it is
    /// over.
    asked: Option<(u64, Question)>,
    since: Option<Time>,
    hears_since: Option<Time>,
    /// When the pause began that Scribe was opened in, until that was seen.
    paused_before: Option<Time>,
    told: Option<Shown>,
}

impl Told {
    /// What to tell, if it is not what was told last.
    fn next(&mut self, seen: Option<Seen>, now: Time) -> Option<Option<Shown>> {
        let shown = self.look(seen, now);
        if shown == self.told {
            return None;
        }
        self.told.clone_from(&shown);
        Some(shown)
    }

    /// What to show, whether it was told or not.
    fn look(&mut self, seen: Option<Seen>, now: Time) -> Option<Shown> {
        if seen == self.seen {
            return self.shown.clone();
        }
        let shown = seen.as_ref().map(|seen| {
            let same = |last: &Seen| (last.status, &last.asked) == (seen.status, &seen.asked);
            if !self.seen.as_ref().is_some_and(same) {
                self.since = Some(match seen.status {
                    Status::Paused { .. } => self.paused_before.take().unwrap_or(now),
                    _ => now,
                });
                if seen.status != Status::Starting {
                    self.paused_before = None;
                }
            }
            // The microphone stays open through a hiccup of the database.
            self.hears_since = match hears(seen.status) {
                true => self.hears_since.or(Some(now)),
                false => None,
            };
            let asked = seen.asked.as_ref().map(|question| {
                let number = match &self.asked {
                    Some((number, last)) if last.id == question.id => *number,
                    _ => new_number(),
                };
                self.asked = Some((number, question.clone()));
                shown::Asked {
                    number,
                    about: &question.about,
                    since: question.since,
                }
            });
            let known = shown::Known {
                status: seen.status,
                asked,
                apps: &seen.apps,
                since: self.hears_since.or(self.since),
                asks_when_away: seen.asks_when_away,
            };
            shown(&known, clock)
        });
        self.seen = seen;
        self.shown.clone_from(&shown);
        shown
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

    /// The Timeline looked first. The shell still has to be told.
    #[test]
    fn a_look_takes_nothing_from_what_is_told() {
        let mut told = Told::default();
        let looked = told.look(seen(Status::Listening), at(1));
        let listening = format!("Listening since {}", clock(at(1)));
        assert_eq!(looked.unwrap().text, listening);
        assert_eq!(text(&mut told, Status::Listening, 2), Some(listening));
        assert_eq!(text(&mut told, Status::Listening, 3), None);
    }

    #[test]
    fn a_pause_from_before_scribe_was_opened_keeps_its_time() {
        let paused = Status::Paused { until: None };
        let opened = || Told {
            paused_before: Some(at(1)),
            ..Told::default()
        };
        let mut told = opened();
        text(&mut told, Status::Starting, 4);
        let words = |minute| Some(format!("Paused: you paused it at {}", clock(at(minute))));
        assert_eq!(text(&mut told, paused, 5), words(1));
        // Only that one.
        text(&mut told, Status::Listening, 6);
        assert_eq!(text(&mut told, paused, 7), words(7));
        let mut told = opened();
        text(&mut told, Status::Listening, 5);
        assert_eq!(text(&mut told, paused, 7), words(7));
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
