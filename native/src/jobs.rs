//! Where a page's engine calls run: off the UI thread, each page's queue on
//! a thread of its own and a call that can block on one of its own, so the
//! window never waits for the engine.
//!
//! In the app this is exactly `std::thread::Builder` with the thread's
//! name. The web demo (`native/web-demo`, `docs/WEB-DEMO.md`) compiles the
//! same pages for a browser, which has no threads: there a queue is drained
//! on the UI thread's event loop and a call runs on its next turn. Its
//! engines are the pages' fixture engines, which answer at once.
#![forbid(unsafe_code)]

use std::sync::mpsc::Receiver;

/// Runs `run` on each job `jobs` brings, in order, until every sender is
/// gone: on a thread of its own named `name`.
pub fn serve<J: Send + 'static>(
    name: &str,
    jobs: Receiver<J>,
    mut run: impl FnMut(J) + Send + 'static,
) -> std::io::Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                for job in jobs {
                    run(job);
                }
            })
            .map(drop)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = name;
        web::serve(jobs, Box::new(move |job| run(job)));
        Ok(())
    }
}

/// Runs `job` once, on a thread of its own named `name`.
pub fn spawn(name: &str, job: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::Builder::new()
            .name(name.into())
            .spawn(job)
            .map(drop)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = name;
        slint::Timer::single_shot(std::time::Duration::ZERO, job);
        Ok(())
    }
}

/// The browser's stand-in for a queue's thread: the UI thread looks for
/// jobs every few milliseconds while the queue has a sender.
#[cfg(target_arch = "wasm32")]
mod web {
    use std::sync::mpsc::{Receiver, TryRecvError};
    use std::time::Duration;

    const EVERY: Duration = Duration::from_millis(10);

    pub fn serve<J: 'static>(jobs: Receiver<J>, run: Box<dyn FnMut(J)>) {
        drain(jobs, run);
    }

    fn drain<J: 'static>(jobs: Receiver<J>, mut run: Box<dyn FnMut(J)>) {
        loop {
            match jobs.try_recv() {
                Ok(job) => run(job),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        slint::Timer::single_shot(EVERY, move || drain(jobs, run));
    }
}
