//! The Microphone page's real engine (`CoreMicrophone`) on the real engine
//! started headless in a temporary folder, as `main` starts it: the stored
//! settings, a save of each kind read back, and the three audio commands'
//! answers. Every call runs on a thread of its own under a deadline, so an
//! engine that hangs fails the test instead of holding it up.
//!
//! The device list and the test clip reach the sound system, so they run on
//! a CI runner only (`CI=true`, which has no input device), never on a
//! developer's machine, where they could open a real microphone.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use scribe_core::host::Flavor;
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::microphone::engine::{
        Change, CoreMicrophone, Field, MicSettings, MicrophoneEngine, Switch,
    },
    shutdown::EngineShutdown,
    state::ShellState,
};

/// The longest any call may take; a test clip records 1.6 s.
const DEADLINE: Duration = Duration::from_secs(30);

/// Runs `call` on a thread named `name` and gives its answer, or fails when
/// none comes within [`DEADLINE`].
fn within<R: Send + 'static>(name: &str, call: impl FnOnce() -> R + Send + 'static) -> R {
    let (send, answer) = mpsc::channel();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let _ = send.send(call());
        })
        .expect("the call's thread starts");
    answer
        .recv_timeout(DEADLINE)
        .unwrap_or_else(|_| panic!("{name} gave no answer within {DEADLINE:?}"))
}

/// A runner of the continuous integration, where the sound system may be
/// reached (no device is there).
fn on_ci() -> bool {
    std::env::var("CI").is_ok_and(|v| v == "true")
}

#[test]
fn the_page_runs_on_the_real_engine() {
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
    let page = Arc::new(CoreMicrophone(core.clone()));

    // The stored settings: the engine's defaults, the default device.
    let p = page.clone();
    let settings = within("settings", move || p.settings()).expect("the settings are read");
    assert_eq!(settings, MicSettings::default());
    assert_eq!(settings.selected_mic_id, None);

    // A save of each kind, its answer the stored settings, read back.
    let saves = [
        Change::Mic(Some("usb-test-device".into())),
        Change::Mic(None),
        Change::Switch(Switch::SilenceTrim, !settings.silence_trim),
        Change::Ms(Field::Shortest, 450),
    ];
    let mut expected = settings;
    for change in saves {
        expected.apply(&change);
        let p = page.clone();
        let what = change.describe();
        let stored = within("save", move || p.save(&change))
            .unwrap_or_else(|e| panic!("{what}: {} ({})", e.message, e.code));
        assert_eq!(stored, expected, "{what}: the answer");
        let p = page.clone();
        let read = within("settings", move || p.settings()).unwrap();
        assert_eq!(read, expected, "{what}: read back");
    }

    // No clip recorded yet: the engine says so.
    let p = page.clone();
    let clip = within("test_clip", move || p.test_clip());
    assert_eq!(clip.unwrap_err().code, "no_test_clip");

    if on_ci() {
        // A machine with no input device: the list answers either way.
        let p = page.clone();
        match within("microphones", move || p.microphones()) {
            Ok(list) => eprintln!("the runner lists {} input devices", list.len()),
            Err(error) => eprintln!("the runner's list is refused ({})", error.code),
        }
        // A test clip answers rather than hangs; with no device it fails.
        let p = page.clone();
        match within("record_test", move || p.record_test(1_600)) {
            Ok(()) => eprintln!("the runner recorded a test clip"),
            Err(error) => eprintln!("the runner's test clip is refused ({})", error.code),
        }
    } else {
        eprintln!(
            "the device list and the test clip are left to a CI runner: here they could open a real microphone"
        );
    }

    let shutdown = EngineShutdown::new(move || core.shutdown());
    let _ = shutdown.run("test");
}
