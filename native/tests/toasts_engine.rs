//! "Transcribe anyway" (`CoreToasts`) on the real engine started headless in
//! a temporary folder, as `main` starts it: before the engine runs it says
//! so, and once it runs, with no kept recording, the dictation worker
//! answers `nothing_heard_missing` in time. A lock taken twice (the worker
//! waiting on itself) would hang here, which a fixture engine cannot show,
//! so each call runs on a thread of its own with a deadline.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use scribe_core::{error::CommandError, host::Flavor};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    shutdown::EngineShutdown,
    state::ShellState,
    toasts::{
        engine::{CoreToasts, ToastEngine},
        model::Transcribed,
    },
};

/// `engine.transcribe_anyway()` on a thread of its own, within `deadline`.
fn within(engine: Arc<CoreToasts>, deadline: Duration) -> Result<Transcribed, CommandError> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(engine.transcribe_anyway());
    });
    receive
        .recv_timeout(deadline)
        .expect("\"Transcribe anyway\" answered in time")
}

#[test]
fn transcribe_anyway_runs_on_the_real_engine() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(
        NativeHost::new(
            Folders::under(dir.path()).paths(),
            Flavor::Dev,
            Arc::new(ShellState::new()),
            Box::new(NoWindow),
            false,
        )
        .unwrap(),
    );
    let toasts = Arc::new(CoreToasts(host.cell().clone()));

    // The window opens before the engine runs.
    let early = within(toasts.clone(), Duration::from_secs(5)).unwrap_err();
    assert_eq!(early.code, "engine_not_ready");

    let core = engine::start(host).expect("the engine starts");
    // Nothing was kept: the worker says so, and does not hang.
    let missing = within(toasts, Duration::from_secs(20)).unwrap_err();
    assert_eq!(missing.code, "nothing_heard_missing", "{}", missing.code);

    let shutdown = EngineShutdown::new(move || core.shutdown());
    let _ = shutdown.run("test");
}
