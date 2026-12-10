//! The native shell's exit (`engine::stop`, what `main` runs on quit) on
//! the real engine started headless in a temporary folder: it cancels the
//! model downloads before `Core::shutdown`, so none is left with its `.part`
//! file and none starts after. Today's app does not (`Core::shutdown` leaves
//! downloads alone; docs/PARITY.md).

use std::sync::Arc;

use scribe_core::host::Flavor;
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    state::ShellState,
};

#[test]
fn the_shells_exit_stops_model_downloads_before_the_engine() {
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
    let core = engine::start(host).expect("the engine starts");
    let downloads = core.backend().model_downloads();
    assert!(
        !downloads.is_closing(),
        "downloads may start while the shell runs"
    );

    let began = std::time::Instant::now();
    engine::stop(&core);
    assert!(
        downloads.is_closing(),
        "the exit cancels the model downloads, so none starts after it"
    );
    assert!(
        began.elapsed() < engine::DOWNLOADS_STOP_WAIT,
        "with no download running the exit does not wait for one"
    );
    // A second call (the exit path can run twice) is harmless.
    engine::stop(&core);
}
