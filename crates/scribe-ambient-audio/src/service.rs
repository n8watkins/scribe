//! A [`Listener`] on a thread of its own, with the real clock.

use std::{
    io,
    thread::{self, JoinHandle},
    time::Duration,
};

use crossbeam_channel::{bounded, unbounded, RecvTimeoutError, Sender};

use crate::listener::{Event, Listener, Reason};

/// How often the sound that arrived is worked on. In one go rather than with
/// every 10 ms the microphone delivers, so the processor can rest.
const EVERY: Duration = Duration::from_millis(100);

enum Command {
    Start,
    Stop(Reason),
    Cut,
    Sleep,
    Wake,
}

/// Listens until it is dropped. Every method returns when the thing is done
/// and its events were handed out: after [`Service::stop`] the microphone is
/// closed.
pub struct Service {
    commands: Option<Sender<(Command, Sender<()>)>>,
    thread: Option<JoinHandle<()>>,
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
        let thread = thread::Builder::new()
            .name("scribe-ambient".to_string())
            .spawn(move || loop {
                let done = match received.recv_timeout(EVERY) {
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
                if let Some(done) = done {
                    let _ = done.send(());
                }
            })?;
        Ok(Self {
            commands: Some(commands),
            thread: Some(thread),
        })
    }

    /// See [`Listener::start`].
    pub fn start(&self) {
        self.run(Command::Start);
    }

    /// See [`Listener::stop`].
    pub fn stop(&self, reason: Reason) {
        self.run(Command::Stop(reason));
    }

    /// See [`Listener::cut`].
    pub fn cut(&self) {
        self.run(Command::Cut);
    }

    /// See [`Listener::sleep`]. Windows waits about two seconds for a
    /// program before it sleeps.
    pub fn sleep(&self) {
        self.run(Command::Sleep);
    }

    /// See [`Listener::wake`].
    pub fn wake(&self) {
        self.run(Command::Wake);
    }

    fn run(&self, command: Command) {
        let (done, finished) = bounded(1);
        if let Some(commands) = &self.commands {
            if commands.send((command, done)).is_ok() {
                let _ = finished.recv();
            }
        }
    }
}

impl Drop for Service {
    /// Ends the phrase, closes the microphone and hands out the last events.
    fn drop(&mut self) {
        self.commands = None;
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                log::error!("The all-day listening thread panicked");
            }
        }
    }
}
