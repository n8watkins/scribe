//! Diagnosis only (branch `test/mic-exit-crash`, not for merging): which
//! part of a refused test clip makes the process crash with
//! STATUS_ACCESS_VIOLATION on a Windows runner (run 48363639503).
//!
//! `variants` runs each variant below many times, each run in a process of
//! its own (this test binary again, `child`), and prints how each process
//! ended and the last step it reached. It runs only with
//! `SCRIBE_EXIT_CRASH=1` on a CI runner (no microphone there); the ordinary
//! test run skips it.
// One FFI call, `hold_com`, to keep COM initialized on the test's thread.
#![allow(unsafe_code)]

use std::io::{Read as _, Write as _};
use std::process::{Command, Stdio};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use scribe_core::{core::Core, host::Flavor};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::microphone::engine::{CoreMicrophone, MicrophoneEngine},
    shutdown::EngineShutdown,
    state::ShellState,
};

const VARIANT_VAR: &str = "SCRIBE_EXIT_CRASH_VARIANT";

/// Each variant: what the child does before its test returns and the
/// process ends.
const VARIANTS: &[&str] = &[
    // The engine alone: start, shut down, end.
    "control",
    // The device list only, then end at once.
    "list_exit",
    // A refused test clip, then end at once (no shutdown).
    "refused_exit",
    // A refused test clip, the engine shut down, then end.
    "refused_shutdown",
    // A refused test clip, 5 s, then end (no shutdown).
    "refused_wait",
    // A refused test clip, 5 s, the engine shut down, then end (main's form).
    "refused_wait_shutdown",
    // Sounds off, a refused test clip, then end at once: no error cue.
    "refused_sounds_off_exit",
    // Five refused test clips in a row, then end at once.
    "refused_x5_exit",
    // The engine, the error cue alone (no clip, no notification), end at once.
    "sound_only_exit",
    // No engine: one notification as the engine raises it, end at once.
    "notify_only_exit",
    // No engine: one notification, 5 s, then end.
    "notify_only_wait",
    // Run 48363639503's shape: the device list on a thread of its own, then
    // a test clip on another, then the shutdown.
    "threads_list_then_record",
    // The same with COM kept initialized on the test's own thread, as an
    // app's window thread keeps it.
    "threads_list_then_record_com_held",
    // Two device lists, each on a thread of its own: no cue, no
    // notification.
    "threads_list_then_list",
    "threads_list_then_list_com_held",
    // COM held, a refused test clip on this thread: then end at once, end
    // with sounds off, end after 5 s, end after the shutdown.
    "com_held_refused_exit",
    "com_held_refused_sounds_off_exit",
    "com_held_refused_wait",
    "com_held_refused_shutdown",
    // COM held, no engine: one notification, then end at once.
    "com_held_notify_exit",
];

/// Joins the multithreaded apartment on this thread and never leaves it;
/// COM still leaves it when the thread ends (run 48406020546). With
/// `SCRIBE_EXIT_CRASH_HOLD=mta_usage`, one use of the multithreaded
/// apartment for the process instead (`CoIncrementMTAUsage`, as
/// `engine::start` does on feat/native-home-page), which no thread's end
/// gives back.
fn hold_com() {
    #[cfg(windows)]
    {
        #[link(name = "ole32")]
        unsafe extern "system" {
            fn CoInitializeEx(reserved: *const std::ffi::c_void, coinit: u32) -> i32;
            fn CoIncrementMTAUsage(cookie: *mut *mut std::ffi::c_void) -> i32;
        }
        if std::env::var("SCRIBE_EXIT_CRASH_HOLD").as_deref() == Ok("mta_usage") {
            let mut cookie = std::ptr::null_mut();
            let result = unsafe { CoIncrementMTAUsage(&mut cookie) };
            step(&format!("CoIncrementMTAUsage {result:#x}"));
        } else {
            // COINIT_MULTITHREADED.
            let result = unsafe { CoInitializeEx(std::ptr::null(), 0) };
            step(&format!("CoInitializeEx {result:#x}"));
        }
    }
}

/// Runs `call` on a thread of its own and waits for it to end.
fn on_thread<R: Send + 'static>(call: impl FnOnce() -> R + Send + 'static) -> R {
    std::thread::spawn(call).join().expect("the call's thread")
}

fn list_on_thread(core: &Core) {
    let page = CoreMicrophone(core.clone());
    let list = on_thread(move || page.microphones().map(|l| l.len()));
    step(&format!("microphones on a thread {list:?}"));
}

fn record_on_thread(core: &Core) {
    let page = CoreMicrophone(core.clone());
    let answer = on_thread(move || page.record_test(1_600).map_err(|e| e.code));
    step(&format!("record_test on a thread {answer:?}"));
}

fn on_ci() -> bool {
    std::env::var("CI").is_ok_and(|v| v == "true")
}

fn step(what: &str) {
    println!("step:{what}");
    let _ = std::io::stdout().flush();
}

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
    let outcome = shutdown.run("test");
    step(&format!("shutdown {outcome:?}"));
}

fn refused(core: &Core) {
    let page = CoreMicrophone(core.clone());
    match page.record_test(1_600) {
        Ok(()) => step("record_test ok"),
        Err(error) => step(&format!("record_test refused ({})", error.code)),
    }
}

fn notify() {
    let sender = scribe_desktop::notify::Sender::new("com.natkins.scribe.dev.native", false);
    let shown = scribe_desktop::notify::show(&sender, "Microphone not found", "Diagnosis");
    step(&format!("notify handed over {shown:?}"));
}

fn run(variant: &str) {
    match variant {
        "control" => {
            let (_dir, core) = started();
            stop(core);
        }
        "list_exit" => {
            let (dir, core) = started();
            let list = CoreMicrophone(core.clone()).microphones();
            step(&format!("microphones {:?}", list.map(|l| l.len())));
            std::mem::forget(dir);
        }
        "refused_exit" => {
            let (dir, core) = started();
            refused(&core);
            std::mem::forget(dir);
        }
        "refused_shutdown" => {
            let (_dir, core) = started();
            refused(&core);
            stop(core);
        }
        "refused_wait" => {
            let (_dir, core) = started();
            refused(&core);
            std::thread::sleep(Duration::from_secs(5));
        }
        "refused_wait_shutdown" => {
            let (_dir, core) = started();
            refused(&core);
            std::thread::sleep(Duration::from_secs(5));
            stop(core);
        }
        "refused_sounds_off_exit" => {
            let (dir, core) = started();
            let mut patch = serde_json::Map::new();
            patch.insert("soundsEnabled".into(), false.into());
            let stored =
                scribe_core::settings_store::patch_settings_now(&core, &patch).expect("sounds off");
            assert!(!stored.sounds_enabled);
            refused(&core);
            std::mem::forget(dir);
        }
        "refused_x5_exit" => {
            let (dir, core) = started();
            for _ in 0..5 {
                refused(&core);
            }
            std::mem::forget(dir);
        }
        "sound_only_exit" => {
            let (dir, core) = started();
            scribe_core::sounds::play(core.backend(), scribe_core::sounds::Cue::Error);
            step("cue queued");
            std::mem::forget(dir);
        }
        "notify_only_exit" => notify(),
        "notify_only_wait" => {
            notify();
            std::thread::sleep(Duration::from_secs(5));
        }
        "threads_list_then_record" | "threads_list_then_record_com_held" => {
            if variant.ends_with("com_held") {
                hold_com();
            }
            let (_dir, core) = started();
            list_on_thread(&core);
            record_on_thread(&core);
            stop(core);
        }
        "threads_list_then_list" | "threads_list_then_list_com_held" => {
            if variant.ends_with("com_held") {
                hold_com();
            }
            let (_dir, core) = started();
            list_on_thread(&core);
            list_on_thread(&core);
            stop(core);
        }
        "com_held_refused_exit" => {
            hold_com();
            let (dir, core) = started();
            refused(&core);
            std::mem::forget(dir);
        }
        "com_held_refused_sounds_off_exit" => {
            hold_com();
            let (dir, core) = started();
            let mut patch = serde_json::Map::new();
            patch.insert("soundsEnabled".into(), false.into());
            scribe_core::settings_store::patch_settings_now(&core, &patch).expect("sounds off");
            refused(&core);
            std::mem::forget(dir);
        }
        "com_held_refused_wait" => {
            hold_com();
            let (dir, core) = started();
            refused(&core);
            std::thread::sleep(Duration::from_secs(5));
            std::mem::forget(dir);
        }
        "com_held_refused_shutdown" => {
            hold_com();
            let (_dir, core) = started();
            refused(&core);
            stop(core);
        }
        "com_held_notify_exit" => {
            hold_com();
            notify();
        }
        other => panic!("no variant {other}"),
    }
    step("returning");
}

/// The child's side; does nothing in an ordinary run.
#[test]
fn child() {
    let Ok(variant) = std::env::var(VARIANT_VAR) else {
        return;
    };
    step("begin");
    run(&variant);
}

/// How one child process ended.
struct Ended {
    code: Option<i32>,
    last_step: String,
    harness_done: bool,
    secs: f32,
}

fn one(variant: &str) -> Ended {
    let began = Instant::now();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["child", "--exact", "--nocapture", "--test-threads=1"])
        .env(VARIANT_VAR, variant)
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
        .recv_timeout(Duration::from_secs(90))
        .unwrap_or_else(|_| panic!("{variant}: the child never ended"));
    let last_step = said
        .lines()
        .filter_map(|l| l.split_once("step:").map(|(_, s)| s.to_string()))
        .next_back()
        .unwrap_or_else(|| "none".into());
    Ended {
        code: status.ok().and_then(|s| s.code()),
        last_step,
        harness_done: said.contains("test result:"),
        secs: began.elapsed().as_secs_f32(),
    }
}

#[test]
fn variants() {
    if !on_ci()
        || std::env::var("SCRIBE_EXIT_CRASH").as_deref() != Ok("1")
        || std::env::var(VARIANT_VAR).is_ok()
    {
        return;
    }
    let runs: usize = std::env::var("SCRIBE_EXIT_CRASH_RUNS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(10);
    let mut table = Vec::new();
    // `SCRIBE_EXIT_CRASH_ONLY`: a comma list of the variants to run.
    let only = std::env::var("SCRIBE_EXIT_CRASH_ONLY").unwrap_or_default();
    let chosen = |v: &&&str| only.is_empty() || only.split(',').any(|o| o == **v);
    for variant in VARIANTS.iter().filter(chosen) {
        let mut crashed = 0;
        for run in 0..runs {
            let ended = one(variant);
            let ok = ended.code == Some(0);
            if !ok {
                crashed += 1;
            }
            let line = format!(
                "{variant} #{run}: code {} ({}), last step `{}`, harness finished: {}, {:.1} s",
                ended
                    .code
                    .map_or("none".to_string(), |c| format!("{:#010x}", c as u32)),
                if ok { "ok" } else { "CRASHED" },
                ended.last_step,
                ended.harness_done,
                ended.secs,
            );
            println!("{line}");
        }
        table.push(format!("| {variant} | {crashed} of {runs} |"));
    }
    println!("\n| variant | crashed |\n| --- | --- |");
    for row in &table {
        println!("{row}");
    }
}
