//! A [`Listener`] on a thread of its own, with the real clock.

use std::{
    fmt, io,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, PoisonError,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use crossbeam_channel::{bounded, unbounded, Receiver, RecvTimeoutError, Sender};

use crate::listener::{Event, Listener, Reason};

/// How often the sound that arrived is worked on. In one go rather than with
/// every 10 ms the microphone delivers, so the processor can rest.
const EVERY: Duration = Duration::from_millis(100);
/// Longest wait for the thread to do something. A driver may hang when a
/// microphone is closed, and a disk when a phrase is finished.
const PATIENCE: Duration = Duration::from_secs(10);
/// Checks in a row ([`Service::check`]) that must find the thread at the same
/// place before it counts as stuck. Checks and not seconds: after the PC
/// slept, hours have passed and nobody was stuck.
const STUCK_AFTER: u32 = 10;

/// Why the listening thread did not do what it was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceError {
    /// It panicked. Nothing listens any more.
    Gone,
    /// It did not get to it in time. It still will when it can, and until
    /// then **the microphone may be open**.
    Stuck,
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Gone => "the listening thread has ended",
            Self::Stuck => "the listening thread does not answer",
        })
    }
}

impl std::error::Error for ServiceError {}

enum Command {
    Start,
    Stop(Reason),
    Cut,
    Sleep,
    Wake,
}

/// Listens until it is dropped. When a method returns `Ok`, the thing is done
/// and its events were handed out: after [`Service::stop`] the microphone is
/// closed. They wait up to ten seconds for that, so none belongs on a thread
/// that draws a window.
pub struct Service {
    commands: Option<Sender<(Command, Sender<()>)>>,
    thread: Option<JoinHandle<()>>,
    /// Closed when the thread is over.
    over: Receiver<()>,
    /// Goes up with everything the thread does.
    turns: Arc<AtomicU64>,
    /// Commands it was given, and how many of them it has done.
    given: AtomicU64,
    done: Arc<AtomicU64>,
    /// The last command nobody waited for any longer.
    late: AtomicU64,
    /// Where the last checks found it, and how many of them.
    checked: Mutex<(u64, u32)>,
    patience: Duration,
}

impl Service {
    /// `on_event` runs on the listening thread and holds up nothing but that:
    /// sound waits meanwhile, for up to 30 seconds. It must not call the
    /// service.
    pub fn spawn(
        mut listener: Listener,
        mut on_event: impl FnMut(Event) + Send + 'static,
    ) -> io::Result<Self> {
        let (commands, received) = unbounded::<(Command, Sender<()>)>();
        let (alive, over) = bounded::<()>(0);
        let turns = Arc::new(AtomicU64::new(0));
        let turn = Arc::clone(&turns);
        let done = Arc::new(AtomicU64::new(0));
        let count = Arc::clone(&done);
        let thread = thread::Builder::new()
            .name("scribe-ambient".to_string())
            .spawn(move || {
                let _alive = alive;
                loop {
                    turn.fetch_add(1, Ordering::Relaxed);
                    let waits = match received.recv_timeout(EVERY) {
                        Ok((command, done)) => {
                            match command {
                                Command::Start => listener.start(),
                                Command::Stop(reason) => listener.stop(reason),
                                Command::Cut => listener.cut(),
                                Command::Sleep => listener.sleep(),
                                Command::Wake => listener.wake(),
                            }
                            Some(done)
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            listener.step();
                            None
                        }
                        Err(RecvTimeoutError::Disconnected) => {
                            listener.stop(Reason::NotRunning);
                            listener.events().into_iter().for_each(&mut on_event);
                            return;
                        }
                    };
                    listener.events().into_iter().for_each(&mut on_event);
                    if let Some(waits) = waits {
                        count.fetch_add(1, Ordering::SeqCst);
                        let _ = waits.send(());
                    }
                }
            })?;
        Ok(Self {
            commands: Some(commands),
            thread: Some(thread),
            over,
            turns,
            given: AtomicU64::new(0),
            done,
            late: AtomicU64::new(0),
            checked: Mutex::new((0, 0)),
            patience: PATIENCE,
        })
    }

    /// See [`Listener::start`].
    pub fn start(&self) -> Result<(), ServiceError> {
        self.run(Command::Start)
    }

    /// See [`Listener::stop`].
    pub fn stop(&self, reason: Reason) -> Result<(), ServiceError> {
        self.run(Command::Stop(reason))
    }

    /// See [`Listener::cut`].
    pub fn cut(&self) -> Result<(), ServiceError> {
        self.run(Command::Cut)
    }

    /// See [`Listener::sleep`]. Windows waits about two seconds for a
    /// program before it sleeps.
    pub fn sleep(&self) -> Result<(), ServiceError> {
        self.run(Command::Sleep)
    }

    /// See [`Listener::wake`].
    pub fn wake(&self) -> Result<(), ServiceError> {
        self.run(Command::Wake)
    }

    /// Whether the thread still works and has done what it was asked. Call it
    /// about once a second; it never waits. A listener that hangs reports
    /// nothing, so without this its last state would be shown for good.
    pub fn check(&self) -> Result<(), ServiceError> {
        if self.thread.as_ref().is_none_or(JoinHandle::is_finished) {
            return Err(ServiceError::Gone);
        }
        if self.done.load(Ordering::SeqCst) < self.late.load(Ordering::SeqCst) {
            return Err(ServiceError::Stuck);
        }
        let turn = self.turns.load(Ordering::Relaxed);
        let mut checked = self.checked.lock().unwrap_or_else(PoisonError::into_inner);
        if checked.0 != turn {
            *checked = (turn, 0);
        }
        checked.1 = checked.1.saturating_add(1);
        match checked.1 > STUCK_AFTER {
            true => Err(ServiceError::Stuck),
            false => Ok(()),
        }
    }

    fn run(&self, command: Command) -> Result<(), ServiceError> {
        let (done, finished) = bounded(1);
        let commands = self.commands.as_ref().ok_or(ServiceError::Gone)?;
        // The engine gives one command at a time, so they are done in the
        // order of their numbers.
        let number = self.given.fetch_add(1, Ordering::SeqCst) + 1;
        commands
            .send((command, done))
            .map_err(|_| ServiceError::Gone)?;
        finished
            .recv_timeout(self.patience)
            .map_err(|error| match error {
                RecvTimeoutError::Timeout => {
                    self.late.fetch_max(number, Ordering::SeqCst);
                    ServiceError::Stuck
                }
                RecvTimeoutError::Disconnected => ServiceError::Gone,
            })
    }
}

impl Drop for Service {
    /// Ends the phrase, closes the microphone and hands out the last events.
    /// A thread that hangs is left behind.
    fn drop(&mut self) {
        self.commands = None;
        if self.over.recv_timeout(self.patience) == Err(RecvTimeoutError::Timeout) {
            log::error!("The all-day listening thread does not end");
            return;
        }
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                log::error!("The all-day listening thread panicked");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        input::{Input, InputError, OpenInput, Sink},
        Clock, RealDisk, Rules, Scorer, SystemClock, WINDOW,
    };

    struct Deaf;

    impl Scorer for Deaf {
        fn score(&mut self, _: &[f32; WINDOW]) -> f32 {
            0.0
        }

        fn reset(&mut self) {}
    }

    /// A driver that hangs when it is closed, until it is let go, or one so
    /// broken that opening it panics.
    struct BadDriver {
        hangs: Option<Receiver<()>>,
    }

    struct Hangs(Receiver<()>);

    impl Drop for Hangs {
        fn drop(&mut self) {
            let _ = self.0.recv();
        }
    }

    impl Input for BadDriver {
        fn open(&mut self, _: Sink) -> Result<OpenInput, InputError> {
            let hangs = self.hangs.take().expect("a driver that panics");
            Ok(OpenInput {
                rate: 16_000,
                stream: Box::new(Hangs(hangs)),
            })
        }

        fn muted(&self) -> Option<bool> {
            None
        }
    }

    /// Long enough for a thread that does answer, on the busiest machine.
    const PLENTY: Duration = Duration::from_secs(60);
    /// For a thread that hangs: the wait is meant to run out.
    const SHORT: Duration = Duration::from_millis(300);

    fn service(hangs: Option<Receiver<()>>) -> (Service, tempfile::TempDir) {
        let folder = tempfile::tempdir().unwrap();
        let listener = Listener::new(
            folder.path(),
            Rules::default(),
            Box::new(Deaf),
            Box::new(BadDriver { hangs }),
            Arc::new(RealDisk::new(|| None)),
            Arc::new(SystemClock::default()) as Arc<dyn Clock>,
            None,
        );
        let mut service = Service::spawn(listener, |_| {}).unwrap();
        service.patience = PLENTY;
        (service, folder)
    }

    #[test]
    fn a_driver_that_hangs_is_noticed_and_holds_nobody_up() {
        let (let_go, hangs) = bounded(0);
        let (mut service, _folder) = service(Some(hangs));
        assert_eq!(service.start(), Ok(()));
        assert_eq!(service.check(), Ok(()));
        service.patience = SHORT;
        assert_eq!(service.stop(Reason::Paused), Err(ServiceError::Stuck));
        service.patience = PLENTY;
        assert_eq!(service.check(), Err(ServiceError::Stuck));
        // It is let go after all: the thread catches up, and is closed.
        drop(let_go);
        while service.check().is_err() {
            thread::yield_now();
        }
        assert_eq!(service.stop(Reason::Paused), Ok(()));
    }

    #[test]
    fn dropping_a_service_that_hangs_comes_back() {
        let (_let_go, hangs) = bounded(0);
        let (mut service, _folder) = service(Some(hangs));
        assert_eq!(service.start(), Ok(()));
        service.patience = SHORT;
        drop(service);
    }

    #[test]
    fn a_thread_that_panicked_is_gone() {
        let (service, _folder) = service(None);
        assert_eq!(service.check(), Ok(()));
        assert_eq!(service.start(), Err(ServiceError::Gone));
        while service.check() != Err(ServiceError::Gone) {
            thread::yield_now();
        }
        assert_eq!(service.stop(Reason::Paused), Err(ServiceError::Gone));
    }
}
