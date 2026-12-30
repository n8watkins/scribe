//! The listening the engine steers: the real one is a thread
//! ([`Service`]), and a test moves its own.

use std::io;

use scribe_ambient_audio::{Event, Listener, Reason, Service, ServiceError};

/// Where a listener's events go. It never blocks.
pub type OnEvent = Box<dyn FnMut(Event) + Send>;

/// Puts a listener to work. It listens to nothing before [`Ears::start`].
pub type Hire = Box<dyn Fn(Listener, OnEvent) -> io::Result<Box<dyn Ears>> + Send + Sync>;

/// When a method returns `Ok`, it is done and its events were handed out.
/// Dropping it closes the microphone.
pub trait Ears: Send {
    fn start(&self) -> Result<(), ServiceError>;
    fn stop(&self, reason: Reason) -> Result<(), ServiceError>;
    fn cut(&self) -> Result<(), ServiceError>;
    fn sleep(&self) -> Result<(), ServiceError>;
    fn wake(&self) -> Result<(), ServiceError>;
    /// Whether it still works. Asked about once a second.
    fn check(&self) -> Result<(), ServiceError>;
}

impl Ears for Service {
    fn start(&self) -> Result<(), ServiceError> {
        Service::start(self)
    }

    fn stop(&self, reason: Reason) -> Result<(), ServiceError> {
        Service::stop(self, reason)
    }

    fn cut(&self) -> Result<(), ServiceError> {
        Service::cut(self)
    }

    fn sleep(&self) -> Result<(), ServiceError> {
        Service::sleep(self)
    }

    fn wake(&self) -> Result<(), ServiceError> {
        Service::wake(self)
    }

    fn check(&self) -> Result<(), ServiceError> {
        Service::check(self)
    }
}

/// The real one: a thread of its own.
pub fn on_a_thread() -> Hire {
    Box::new(|listener, on_event| {
        let service = Service::spawn(listener, on_event)?;
        Ok(Box::new(service) as Box<dyn Ears>)
    })
}
