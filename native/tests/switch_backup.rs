//! The backup from before the native switch on the real engine, started
//! headless in a temporary folder as `main` starts it: Your data names it
//! with its date and size, "Remove now" removes it, and so does every page
//! action that takes dictated text out of the history ("Last transcript",
//! "All history", turning History off). Each asserts the copy's files are
//! gone and that it is never taken again.

use std::sync::Arc;
use std::time::SystemTime;

use scribe_core::before_native::{self, Outcome};
use scribe_core::host::Flavor;
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::your_data::{
        YourDataController,
        engine::{Change, CoreYourData},
        model::switch_backup_note,
    },
    state::ShellState,
};

/// A data folder the engine wrote (as the Tauri app leaves it) with the
/// backup taken, and the page open on the real engine.
fn backed_up(root: &std::path::Path) -> (scribe_core::core::Core, YourDataController) {
    let host = || {
        Arc::new(
            NativeHost::new(
                Folders::under(root).paths(),
                Flavor::Stable,
                Arc::new(ShellState::new()),
                Box::new(NoWindow),
                false,
            )
            .unwrap(),
        )
    };
    let core = engine::start(host()).expect("the engine starts");
    core.shutdown();
    let data = root.join("data");
    assert_eq!(
        before_native::at_start(&data, "0.21.0", SystemTime::now()),
        Outcome::Taken
    );
    let core = engine::start(host()).expect("the engine starts again");
    let page = YourDataController::new(Arc::new(CoreYourData(core.clone())));
    page.start();
    page.wait_jobs();
    (core, page)
}

fn copy_is_gone(root: &std::path::Path) {
    let data = root.join("data");
    assert!(!data.join(before_native::FOLDER).exists());
    assert_eq!(before_native::info(&data), None);
    // Removed for good: a later start takes none.
    assert_eq!(
        before_native::at_start(&data, "0.21.0", SystemTime::now()),
        Outcome::Done
    );
    assert!(!data.join(before_native::FOLDER).exists());
}

#[test]
fn your_data_names_the_backup_and_remove_now_removes_it() {
    let dir = tempfile::tempdir().unwrap();
    let (core, page) = backed_up(dir.path());
    let backup = page
        .model()
        .switch_backup
        .expect("the page names the backup");
    assert!(backup.bytes > 0);
    assert!(backup.taken_at.is_some());
    let note = switch_backup_note(&backup);
    assert!(note.ends_with("; removed after 30 days"), "{note}");
    assert!(note.contains("KB") || note.contains("MB"), "{note}");

    // The dialog's "Remove backup" was pressed (the frame's confirm, as
    // "All history"); `done` closes it.
    let (closed, wait) = std::sync::mpsc::channel();
    page.remove_backup(move || {
        let _ = closed.send(());
    });
    wait.recv_timeout(std::time::Duration::from_secs(20))
        .expect("the dialog was closed");
    page.wait_jobs();
    assert_eq!(page.model().switch_backup, None);
    assert!(!page.model().removing_backup);
    assert_eq!(page.model().data_error, None);
    copy_is_gone(dir.path());
    core.shutdown();
}

#[test]
fn clearing_history_on_your_data_removes_the_backup() {
    for action in ["last transcript", "all history", "history off"] {
        let dir = tempfile::tempdir().unwrap();
        let (core, page) = backed_up(dir.path());
        assert!(page.model().switch_backup.is_some(), "{action}");
        match action {
            "last transcript" => page.clear_last(),
            "all history" => page.clear_history(false, |ok| assert!(ok)),
            _ => page.set(Change::KeepHistory(false)),
        }
        page.wait_jobs();
        assert_eq!(page.model().switch_backup, None, "{action}");
        copy_is_gone(dir.path());
        core.shutdown();
    }
}
