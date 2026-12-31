//! Both sides of a PC call: two [`Listener`]s with one clock, the microphone
//! as "Me" and what the call app plays as "Them". They are never mixed. The
//! design is in `docs/CALLS.md`.

use std::{
    fmt, io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, PoisonError,
    },
};

use uuid::Uuid;

use crate::{
    cutter::Rules,
    detector::Scorer,
    disk::Disk,
    input::Input,
    listener::{Event, Listener, Reason},
    phrase::{recover, Phrase},
    service::{Service, ServiceError},
    time::{Clock, Time},
};

/// Whose words they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Track {
    /// The microphone.
    Me,
    /// What the call app plays: everyone else.
    Them,
}

impl Track {
    pub const BOTH: [Track; 2] = [Track::Me, Track::Them];
}

/// `me` or `them`, as in a call's folder.
impl fmt::Display for Track {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Me => "me",
            Self::Them => "them",
        })
    }
}

/// Everyone on the call agreed to be recorded. Nothing can be recorded
/// without one, so the only place that may make it is the one that got the
/// user's yes to exactly that question, for this call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Agreed {
    at: Time,
}

impl Agreed {
    /// The user said just now, `at`, that everyone agrees.
    pub fn everyone(at: Time) -> Self {
        Self { at }
    }

    pub fn at(self) -> Time {
        self.at
    }
}

/// The folder of one side of a call, below the folder of all-day listening.
/// The paths of its phrases are relative to it.
pub fn side_folder(folder: &Path, call: Uuid, track: Track) -> PathBuf {
    let call = folder.join("calls").join(call.to_string());
    call.join(track.to_string())
}

/// What one side hears with. Each needs a detector of its own, since that
/// remembers what it just heard.
pub struct Side {
    pub input: Box<dyn Input>,
    pub scorer: Box<dyn Scorer>,
}

/// The two listeners of a call, without a thread: a test runs hours of them
/// in seconds. [`Call`] runs them for real.
pub struct Sides {
    pub me: Listener,
    pub them: Listener,
}

impl Sides {
    /// Opens nothing and writes nothing yet. Both use the same `clock`, so
    /// that their times can be compared.
    pub fn new(
        _: Agreed,
        folder: &Path,
        call: Uuid,
        [me, them]: [Side; 2],
        rules: &Rules,
        disk: &Arc<dyn Disk>,
        clock: &Arc<dyn Clock>,
    ) -> Self {
        let listener = |track, side: Side| {
            Listener::new(
                &side_folder(folder, call, track),
                rules.clone(),
                side.scorer,
                side.input,
                Arc::clone(disk),
                Arc::clone(clock),
                None,
            )
        };
        Self {
            me: listener(Track::Me, me),
            them: listener(Track::Them, them),
        }
    }
}

/// The thread of one side.
struct Line {
    service: Service,
    /// Held while it is told something, so that a stop can't get between the
    /// closing and the opening of [`Call::reopen`] and be undone by it.
    turn: Mutex<()>,
}

impl Line {
    fn tell<T>(&self, run: impl FnOnce(&Service) -> T) -> T {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        run(&self.service)
    }
}

/// Records a call until it is stopped or dropped. Each side has a thread, so
/// one that hangs doesn't hold up the other. The methods wait like those of
/// [`Service`], and always do both sides, also when one of them fails.
pub struct Call {
    me: Line,
    them: Line,
    running: AtomicBool,
}

impl Call {
    /// `on_event` runs on the listening threads. Events of one side come in
    /// order; those of the two sides are to be sorted by their times.
    pub fn spawn(
        sides: Sides,
        on_event: impl Fn(Track, Event) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let on_event = Arc::new(on_event);
        let service = |track, listener| {
            let on_event = Arc::clone(&on_event);
            let service = Service::spawn(listener, move |event| on_event(track, event))?;
            io::Result::Ok(Line {
                service,
                turn: Mutex::new(()),
            })
        };
        Ok(Self {
            me: service(Track::Me, sides.me)?,
            them: service(Track::Them, sides.them)?,
            running: AtomicBool::new(false),
        })
    }

    /// Opens both sides.
    pub fn start(&self) -> Result<(), ServiceError> {
        self.running.store(true, Ordering::SeqCst);
        self.both(Service::start)
    }

    /// Closes both sides and ends the phrases being spoken. [`Call::start`]
    /// goes on with the same call.
    pub fn stop(&self, reason: Reason) -> Result<(), ServiceError> {
        self.running.store(false, Ordering::SeqCst);
        self.both(|side| side.stop(reason))
    }

    /// See [`Listener::sleep`].
    pub fn sleep(&self) -> Result<(), ServiceError> {
        self.both(Service::sleep)
    }

    /// See [`Listener::wake`].
    pub fn wake(&self) -> Result<(), ServiceError> {
        self.both(Service::wake)
    }

    /// Whether both sides still work. See [`Service::check`].
    pub fn check(&self) -> Result<(), ServiceError> {
        // Not in turn: it never waits.
        self.them.service.check().and(self.me.service.check())
    }

    /// Closes one side and opens it again, on the device that is right by
    /// now: another microphone became the default one. Does nothing while the
    /// call is stopped.
    pub fn reopen(&self, track: Track) -> Result<(), ServiceError> {
        let side = match track {
            Track::Me => &self.me,
            Track::Them => &self.them,
        };
        side.tell(|side| {
            if !self.running.load(Ordering::SeqCst) {
                return Ok(());
            }
            side.stop(Reason::NoMicrophone)?;
            side.start()
        })
    }

    fn both(&self, run: impl Fn(&Service) -> Result<(), ServiceError>) -> Result<(), ServiceError> {
        let (them, me) = (self.them.tell(&run), self.me.tell(&run));
        them.and(me)
    }
}

/// Finds the phrases of a call that a crash left behind, like [`recover`]
/// for each side.
pub fn recover_call(
    folder: &Path,
    call: Uuid,
    clock: &dyn Clock,
    rules: &Rules,
    scorer: &mut dyn Scorer,
    known: &dyn Fn(Uuid) -> bool,
) -> io::Result<Vec<(Track, Phrase)>> {
    let mut found = Vec::new();
    for track in Track::BOTH {
        let side = side_folder(folder, call, track);
        let phrases = recover(&side, clock, rules, scorer, known)?;
        found.extend(phrases.into_iter().map(|phrase| (track, phrase)));
    }
    Ok(found)
}
