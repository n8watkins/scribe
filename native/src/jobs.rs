//! Where a page's engine calls run: off the UI thread, each page's queue on
//! a thread of its own and a call that can block on one of its own, so the
//! window never waits for the engine.
//!
//! In the app this is exactly `std::thread::Builder` with the thread's
//! name, and a queue is exactly `std::sync::mpsc`. The web demo
//! (`native/web-demo`, `docs/WEB-DEMO.md`) compiles the same pages for a
//! browser, which has no threads: there a queue is drained on the UI
//! thread's event loop, on the turn after a job is sent, and a call runs on
//! its next turn. Its engines are the pages' fixture engines, which answer
//! at once.
#![forbid(unsafe_code)]

use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
pub use std::sync::mpsc::{Receiver, Sender, channel};
#[cfg(target_arch = "wasm32")]
pub use web::{Receiver, Sender, channel};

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
        jobs.serve(Box::new(move |job| run(job)));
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
        slint::Timer::single_shot(Duration::ZERO, job);
        Ok(())
    }
}

/// Runs `job` once after `delay`: on a thread of its own named `name` that
/// sleeps first (the app), or from the event loop's timer (the web demo).
pub fn after(
    name: &str,
    delay: Duration,
    job: impl FnOnce() + Send + 'static,
) -> std::io::Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                std::thread::sleep(delay);
                job();
            })
            .map(drop)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = name;
        slint::Timer::single_shot(delay, job);
        Ok(())
    }
}

/// The browser's stand-in for a queue and its thread: `std::sync::mpsc`
/// underneath, and a send wakes the UI thread to drain the queue on the
/// event loop's next turn. Nothing runs while the queue is idle.
#[cfg(target_arch = "wasm32")]
mod web {
    use std::sync::mpsc::{self, SendError, TryRecvError};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
    use std::time::Duration;

    type Run<J> = Box<dyn FnMut(J) + Send>;

    struct Queue<J> {
        /// The receiver and the job runner, once `serve` has them; out of
        /// the queue while a drain runs, so a job may send again.
        parts: Option<(mpsc::Receiver<J>, Run<J>)>,
        /// A drain is set for the event loop's next turn.
        woken: bool,
    }

    fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub struct Sender<J> {
        send: mpsc::Sender<J>,
        queue: Arc<Mutex<Queue<J>>>,
    }

    impl<J> Clone for Sender<J> {
        fn clone(&self) -> Self {
            Self {
                send: self.send.clone(),
                queue: self.queue.clone(),
            }
        }
    }

    impl<J: Send + 'static> Sender<J> {
        /// `mpsc::Sender::send`, and a drain on the event loop's next turn.
        pub fn send(&self, job: J) -> Result<(), SendError<J>> {
            self.send.send(job)?;
            wake(&self.queue);
            Ok(())
        }
    }

    pub struct Receiver<J> {
        receive: mpsc::Receiver<J>,
        queue: Arc<Mutex<Queue<J>>>,
    }

    impl<J: Send + 'static> Receiver<J> {
        pub(super) fn serve(self, run: Run<J>) {
            lock(&self.queue).parts = Some((self.receive, run));
            // Jobs sent before the queue was served.
            wake(&self.queue);
        }
    }

    pub fn channel<J>() -> (Sender<J>, Receiver<J>) {
        let (send, receive) = mpsc::channel();
        let queue = Arc::new(Mutex::new(Queue {
            parts: None,
            woken: false,
        }));
        (
            Sender {
                send,
                queue: queue.clone(),
            },
            Receiver { receive, queue },
        )
    }

    fn wake<J: Send + 'static>(queue: &Arc<Mutex<Queue<J>>>) {
        let mut q = lock(queue);
        if q.woken {
            return;
        }
        q.woken = true;
        let queue = queue.clone();
        slint::Timer::single_shot(Duration::ZERO, move || drain(&queue));
    }

    /// Runs every job in the queue, in order. A job sent while one runs
    /// wakes another drain.
    fn drain<J: Send + 'static>(queue: &Arc<Mutex<Queue<J>>>) {
        let parts = {
            let mut q = lock(queue);
            q.woken = false;
            q.parts.take()
        };
        let Some((receive, mut run)) = parts else {
            return;
        };
        loop {
            match receive.try_recv() {
                Ok(job) => run(job),
                Err(TryRecvError::Empty) => break,
                // Every sender is gone: the queue ends, as its thread would.
                Err(TryRecvError::Disconnected) => return,
            }
        }
        lock(queue).parts = Some((receive, run));
    }
}
