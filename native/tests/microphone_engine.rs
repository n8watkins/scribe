//! The Microphone page's real engine (`CoreMicrophone`) on the real engine
//! started headless in a temporary folder, as `main` starts it: the stored
//! settings, a save of each kind read back, and the three audio commands'
//! answers. Every call runs on a thread of its own under a deadline, so an
//! engine that hangs fails the test instead of holding it up.
//!
//! The device list and the test clip reach the sound system, so they run on
//! a CI runner only (`CI=true`, which has no input device), never on a
//! developer's machine, where they could open a real microphone. Each runs
//! in a process of its own (this test binary again, `one_device_call`): a
//! refused test clip makes the engine announce the microphone as off, with
//! the error cue and a Windows notification on threads of their own, and a
//! process that ends while those run can crash on its way out (run
//! 48363639503: STATUS_ACCESS_VIOLATION). The child says its answer before
//! it ends, so an answer is told apart from a crash before one.

use std::io::Read as _;
use std::process::{Command, Stdio};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use scribe_core::{core::Core, host::Flavor};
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

/// The child's line before its answer.
const ANSWERED: &str = "answered:";

/// Which device call a child process makes (`microphones`, `record_test`).
const CALL_VAR: &str = "SCRIBE_MICROPHONE_DEVICE_CALL";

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

/// The real engine, started headless in its own temporary folder.
fn started() -> (tempfile::TempDir, Core) {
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
    (dir, core)
}

fn stop(core: Core) {
    let shutdown = EngineShutdown::new(move || core.shutdown());
    let _ = shutdown.run("test");
}

#[test]
fn the_page_runs_on_the_real_engine() {
    let (_dir, core) = started();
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

    stop(core);
}

/// One device call in a process of its own (see the file's comment): the
/// device list and a test clip on a machine with no input device answer,
/// either way, within the deadline.
#[test]
fn the_device_calls_answer_on_a_machine_with_no_device() {
    if !on_ci() {
        eprintln!(
            "the device list and the test clip are left to a CI runner: here they could open a real microphone"
        );
        return;
    }
    for call in ["microphones", "record_test"] {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "one_device_call",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CALL_VAR, call)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the child process starts");
        let mut stdout = child.stdout.take().unwrap();
        let (send, done) = mpsc::channel();
        std::thread::spawn(move || {
            let mut said = String::new();
            let _ = stdout.read_to_string(&mut said);
            let status = child.wait();
            let _ = send.send((said, status));
        });
        let (said, status) = done
            .recv_timeout(DEADLINE + Duration::from_secs(30))
            .unwrap_or_else(|_| panic!("{call}: the child process never ended"));
        // The harness writes `test one_device_call ... ` with no line end
        // before the test runs, so the answer is found inside its line
        // (run 48373231016).
        let answer = said
            .lines()
            .find_map(|l| l.split_once(ANSWERED).map(|(_, answer)| answer))
            .unwrap_or_else(|| panic!("{call}: no answer before the process ended ({status:?})"));
        eprintln!("{call} answered{answer}; the process ended with {status:?}");
        if !status.as_ref().is_ok_and(|s| s.success()) {
            // Answered, then the process ended badly on its way out (the
            // notification and cue threads): reported, not this test's
            // question.
            eprintln!("{call}: the process ended abnormally after answering ({status:?})");
        }
    }
}

/// The child's side of the test above; does nothing in an ordinary run.
#[test]
fn one_device_call() {
    let Ok(call) = std::env::var(CALL_VAR) else {
        return;
    };
    let (_dir, core) = started();
    let page = Arc::new(CoreMicrophone(core.clone()));
    let answer = match call.as_str() {
        "microphones" => within("microphones", move || page.microphones())
            .map(|list| format!("{} input devices", list.len())),
        "record_test" => {
            within("record_test", move || page.record_test(1_600)).map(|()| "a clip".to_string())
        }
        other => panic!("no device call {other}"),
    };
    let said = match answer {
        Ok(what) => format!(" ok, {what}"),
        Err(error) => format!(" refused ({})", error.code),
    };
    println!("{ANSWERED}{said}");
    use std::io::Write as _;
    let _ = std::io::stdout().flush();
    // The notification and cue an off microphone brings run on threads of
    // their own: give them time to finish before the process ends.
    std::thread::sleep(Duration::from_secs(5));
    stop(core);
}
