//! macOS: the manager lives on the shell's main thread, whose run loop
//! delivers its key events (`global-hotkey` installs its handler on the
//! application's event target and its media-key tap on the main run loop).
//!
//! The manager is made there the first time a key is registered, so starting
//! the service never waits for the main thread. A call made on the main
//! thread runs at once (the shell's setup registers the first hotkeys there,
//! before its event loop starts); a call from any other thread is handed to
//! the shell's run-on-main-thread function and waited for, as the plugin's
//! `run_main_thread!` did (`lib.rs:96`-`:108`).
//!
//! A call on the main thread while another thread's call is in progress is
//! refused rather than waited for, since that call may be waiting for the
//! main thread (`HotkeyService::begin_op`). The engine never registers from
//! the main thread once the loop runs, so this only turns a hang into an
//! error if that rule is ever broken.
//!
//! Built on every system for its tests, with a stand-in main thread.

use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use super::{apply, lock, Backend, HotkeyError, MainThreadTask, Op, Place};

type Manager = Option<Result<Box<dyn Backend + Send>, String>>;
type MakeManager = Arc<dyn Fn() -> Result<Box<dyn Backend + Send>, String> + Send + Sync>;
type RunOnMainThread = Box<dyn Fn(MainThreadTask) -> Result<(), String> + Send + Sync>;

pub(crate) struct MainThread {
    run_on_main_thread: RunOnMainThread,
    on_main_thread: fn() -> bool,
    manager: Arc<Mutex<Manager>>,
    make: MakeManager,
}

impl MainThread {
    pub(crate) fn new(
        run_on_main_thread: RunOnMainThread,
        on_main_thread: fn() -> bool,
        make: MakeManager,
    ) -> Self {
        Self {
            run_on_main_thread,
            on_main_thread,
            manager: Arc::new(Mutex::new(None)),
            make,
        }
    }
}

/// Runs `op` on the main thread's manager, making it first if needed.
fn run_here(manager: &Mutex<Manager>, make: &MakeManager, op: Op) -> Result<(), HotkeyError> {
    let mut manager = lock(manager);
    match manager.get_or_insert_with(|| make()) {
        Ok(backend) => apply(backend.as_ref(), op),
        Err(reason) => Err(HotkeyError::Unavailable(reason.clone())),
    }
}

impl Place for MainThread {
    /// The main thread never waits for another call: that call may be
    /// waiting for the main thread (the service refuses instead).
    fn caller_may_wait(&self) -> bool {
        !(self.on_main_thread)()
    }

    fn run(&self, op: Op) -> Result<(), HotkeyError> {
        if (self.on_main_thread)() {
            return run_here(&self.manager, &self.make, op);
        }
        let (answer, answered) = mpsc::channel();
        let manager = Arc::clone(&self.manager);
        let make = Arc::clone(&self.make);
        (self.run_on_main_thread)(Box::new(move || {
            let _ = answer.send(run_here(&manager, &make, op));
        }))
        .map_err(HotkeyError::Unavailable)?;
        // The task is dropped unanswered when the main thread's loop has
        // ended (the app is quitting).
        answered.recv().unwrap_or(Err(HotkeyError::Stopped))
    }
}

/// Whether this is the process's main thread.
#[cfg(target_os = "macos")]
pub(crate) fn on_the_main_thread() -> bool {
    extern "C" {
        fn pthread_main_np() -> std::os::raw::c_int;
    }
    // SAFETY: takes nothing and only reads the calling thread's identity.
    unsafe { pthread_main_np() == 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkeys::tests::{
        check_many_threads, check_register_unregister_agree, check_taken_fails_alone, recorder,
        toggle, FakeBackend, FakeSystem,
    };
    use crate::hotkeys::HotkeyService;
    use std::sync::OnceLock;
    use std::thread::ThreadId;

    /// A stand-in main thread: runs tasks in order, like a run loop.
    struct FakeMain {
        tasks: Mutex<mpsc::Sender<MainThreadTask>>,
        id: ThreadId,
    }

    fn fake_main() -> &'static FakeMain {
        static MAIN: OnceLock<FakeMain> = OnceLock::new();
        MAIN.get_or_init(|| {
            let (tasks, received) = mpsc::channel::<MainThreadTask>();
            let (id_tx, id_rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = id_tx.send(std::thread::current().id());
                for task in received {
                    task();
                }
            });
            FakeMain {
                tasks: Mutex::new(tasks),
                id: id_rx.recv().unwrap(),
            }
        })
    }

    fn on_fake_main() -> bool {
        std::thread::current().id() == fake_main().id
    }

    fn service_on_fake_main(system: &Arc<FakeSystem>, makes: Arc<Mutex<u32>>) -> HotkeyService {
        let system = Arc::clone(system);
        let place = MainThread::new(
            Box::new(|task| {
                lock(&fake_main().tasks)
                    .send(task)
                    .map_err(|error| error.to_string())
            }),
            on_fake_main,
            Arc::new(move || {
                assert!(on_fake_main(), "the manager is made on the main thread");
                *lock(&makes) += 1;
                Ok(Box::new(FakeBackend(Arc::clone(&system))) as Box<dyn Backend + Send>)
            }),
        );
        HotkeyService::with_place(Box::new(place), recorder().1)
    }

    fn all_calls_on_fake_main(system: &FakeSystem) {
        let calls = lock(&system.calls);
        assert!(!calls.is_empty());
        assert!(calls.iter().all(|(_, thread)| *thread == fake_main().id));
    }

    #[test]
    fn calls_run_on_the_main_thread_and_agree() {
        let system = Arc::new(FakeSystem::default());
        let makes = Arc::new(Mutex::new(0));
        let service = service_on_fake_main(&system, Arc::clone(&makes));
        assert_eq!(
            *lock(&makes),
            0,
            "starting does not wait for the main thread"
        );
        check_register_unregister_agree(&service, &system);
        all_calls_on_fake_main(&system);
        assert_eq!(*lock(&makes), 1, "the manager is made once");
    }

    #[test]
    fn a_taken_key_fails_alone_on_the_main_thread() {
        let system = Arc::new(FakeSystem::default());
        let service = service_on_fake_main(&system, Arc::default());
        check_taken_fails_alone(&service, &system);
        all_calls_on_fake_main(&system);
    }

    #[test]
    fn calls_from_many_threads_reach_the_main_thread() {
        let system = Arc::new(FakeSystem::default());
        let service = service_on_fake_main(&system, Arc::default());
        check_many_threads(&service, &system);
        all_calls_on_fake_main(&system);
    }

    /// The shell's setup registers on the main thread before its loop runs:
    /// that call must not be queued behind itself.
    #[test]
    fn a_call_on_the_main_thread_runs_at_once() {
        let system = Arc::new(FakeSystem::default());
        let service = Arc::new(service_on_fake_main(&system, Arc::default()));
        let (done, finished) = mpsc::channel();
        let on_main = Arc::clone(&service);
        lock(&fake_main().tasks)
            .send(Box::new(move || {
                let _ = done.send(on_main.register(toggle()));
            }))
            .unwrap();
        assert_eq!(
            finished
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap(),
            Ok(())
        );
        assert!(service.is_registered(toggle()));
    }

    /// A main-thread call while another thread's call waits for the main
    /// thread is refused at once instead of hanging both.
    #[test]
    fn a_main_thread_call_during_another_call_is_refused_not_hung() {
        let system = Arc::new(FakeSystem::default());
        let (queued, take) = mpsc::channel::<MainThreadTask>();
        let queued = Mutex::new(queued);
        let place = MainThread::new(
            Box::new(move |task| lock(&queued).send(task).map_err(|e| e.to_string())),
            on_fake_main,
            {
                let system = Arc::clone(&system);
                Arc::new(move || {
                    Ok(Box::new(FakeBackend(Arc::clone(&system))) as Box<dyn Backend + Send>)
                })
            },
        );
        let service = Arc::new(HotkeyService::with_place(Box::new(place), recorder().1));
        // Another thread's call, parked until "the main thread" runs its task.
        let other = Arc::clone(&service);
        let waiting = std::thread::spawn(move || other.register(toggle()));
        let task = take
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the other call reached the main thread");
        // Now the main thread itself calls: refused, not hung.
        let (done, finished) = mpsc::channel();
        let on_main = Arc::clone(&service);
        lock(&fake_main().tasks)
            .send(Box::new(move || {
                let _ = done.send(on_main.register(crate::hotkeys::tests::paste()));
            }))
            .unwrap();
        let refused = finished
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the main-thread call returned");
        assert!(
            matches!(refused, Err(HotkeyError::Unavailable(_))),
            "{refused:?}"
        );
        // The parked call still completes once its task runs.
        lock(&fake_main().tasks).send(task).unwrap();
        assert_eq!(waiting.join().unwrap(), Ok(()));
        assert!(service.is_registered(toggle()));
    }

    #[test]
    fn a_main_thread_that_cannot_take_tasks_is_reported() {
        let place = MainThread::new(
            Box::new(|_| Err("the event loop has ended".into())),
            || false,
            Arc::new(|| unreachable!("never made")),
        );
        let service = HotkeyService::with_place(Box::new(place), recorder().1);
        assert_eq!(
            service.register(toggle()),
            Err(HotkeyError::Unavailable("the event loop has ended".into()))
        );
        assert!(!service.is_registered(toggle()));
    }

    #[test]
    fn a_manager_that_cannot_be_made_refuses_each_key() {
        let place = MainThread::new(
            Box::new(|_| unreachable!("called on the main thread")),
            || true,
            Arc::new(|| Err("no window server".into())),
        );
        let service = HotkeyService::with_place(Box::new(place), recorder().1);
        assert_eq!(
            service.register(toggle()),
            Err(HotkeyError::Unavailable("no window server".into()))
        );
    }
}
