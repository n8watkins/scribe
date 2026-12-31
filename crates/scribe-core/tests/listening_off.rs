//! A Scribe people have holds all-day listening, and nothing of it is on:
//! here the crate is built as it is for the app, unlike in its own tests.

use std::sync::Arc;

use scribe_core::{
    backend::BackendState,
    core::{Core, CoreCell, CoreParts},
    data_hygiene::DataDirs,
    db::Database,
    dictation_worker::DictationWorker,
    host::{Flavor, Host, HostCall, RecordingHost},
    hotkeys::{self, HotkeyAction, HotkeyRuntimeState},
    note_sync::NoteSyncWorker,
    paths::Paths,
    replacements_file::ReplacementStore,
    settings::HotkeySettings,
    speech_engine,
    whisper_server::WarmTranscriber,
};

const LISTENING_KEYS: [&str; 2] = ["Ctrl+Alt+L", "Ctrl+Alt+Backspace"];

fn threads_of_listening() -> usize {
    #[cfg(target_os = "linux")]
    return std::fs::read_dir("/proc/self/task")
        .unwrap()
        .flatten()
        .filter(|task| {
            let name = std::fs::read_to_string(task.path().join("comm")).unwrap_or_default();
            name.contains("ambient")
        })
        .count();
    #[cfg(windows)]
    return windows_thread_names()
        .iter()
        .filter(|name| name.contains("ambient"))
        .count();
    #[cfg(not(any(target_os = "linux", windows)))]
    0
}

#[cfg(windows)]
fn windows_thread_names() -> Vec<String> {
    use windows::{
        core::Owned,
        Win32::System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD,
                THREADENTRY32,
            },
            Threading::{
                GetCurrentProcessId, GetThreadDescription, OpenThread,
                THREAD_QUERY_LIMITED_INFORMATION,
            },
        },
    };

    let mut names = Vec::new();
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    // SAFETY: Windows fills in a structure that says its own size, and a text
    // that is copied; the handles are closed. The few bytes of each text stay
    // until the test ends.
    unsafe {
        let snapshot = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).unwrap());
        let mut more = Thread32First(*snapshot, &mut entry).is_ok();
        while more {
            if entry.th32OwnerProcessID == GetCurrentProcessId() {
                let thread =
                    OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, entry.th32ThreadID);
                if let Ok(thread) = thread {
                    let thread = Owned::new(thread);
                    names.push(GetThreadDescription(*thread).unwrap().to_string().unwrap());
                }
            }
            more = Thread32Next(*snapshot, &mut entry).is_ok();
        }
    }
    names
}

/// The native app says it listens all day. Its two hotkeys are not decided,
/// not saved, not registered and not listed, even with a setup and keys stored
/// by a Scribe that had them; and nothing asks Windows about locking, sleep or
/// who has the microphone, which only an open engine does, each on a thread
/// of its own.
#[test]
fn before_its_pages_exist_nothing_of_it_is_on() {
    // Such a thread would be seen.
    #[cfg(any(target_os = "linux", windows))]
    {
        let (end, ended) = std::sync::mpsc::channel::<()>();
        let (began, begun) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("ambient-calls".into())
            .spawn(move || {
                began.send(()).unwrap();
                let _ = ended.recv();
            })
            .unwrap();
        begun.recv().unwrap();
        assert_eq!(threads_of_listening(), 1);
        drop(end);
        thread.join().unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let [data, cache, logs] = ["data", "cache", "logs"].map(|name| {
        let folder = dir.path().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    });
    let paths = Paths::from_parts(data.clone(), cache.clone(), logs, None, None);
    let host = Arc::new(RecordingHost::new(paths, Flavor::Stable));
    host.listen_all_day();
    let shared: Arc<dyn Host> = host.clone();

    let db = Database::open(data.join("scribe.sqlite3")).unwrap();
    let mut settings = db.get_settings().unwrap();
    hotkeys::give_new_keys(&mut settings.hotkeys, shared.as_ref(), false);
    assert_eq!(settings.hotkeys.toggle_listening, None);
    assert_eq!(settings.hotkeys.delete_last_minutes, None);
    db.save_given_keys(&settings).unwrap();
    db.save_settings(&settings).unwrap();
    let stored = serde_json::to_string(&db.get_settings().unwrap().hotkeys).unwrap();
    for name in ["toggleListening", "deleteLastMinutes"] {
        assert!(!stored.contains(name), "{stored}");
    }

    // As a later Scribe left it.
    settings.listening_set_up = true;
    settings.hotkeys = HotkeySettings {
        toggle_listening: Some(LISTENING_KEYS[0].into()),
        delete_last_minutes: Some(LISTENING_KEYS[1].into()),
        ..settings.hotkeys
    };
    db.save_settings(&settings).unwrap();

    let dirs = DataDirs {
        data_dir: data.clone(),
        cache_dir: cache.clone(),
    };
    let backend = BackendState::new(db, cache.join("recordings"), dirs);
    let measurements = speech_engine::measurements_path(&data);
    let cell = CoreCell::new();
    let parts = CoreParts {
        warm_transcriber: WarmTranscriber::new(shared.clone(), backend.clone(), measurements),
        backend,
        dictation_server: None,
        note_sync: NoteSyncWorker::spawn(cell.clone()),
        dictation_worker: DictationWorker::spawn_on(cell.clone()).unwrap(),
        hotkey_runtime: HotkeyRuntimeState::default(),
        replacements: Arc::new(ReplacementStore::open(data.join("replacements.txt"), &[])),
    };
    let core = Core::new(shared, parts);
    cell.fill(&core);
    hotkeys::setup(&core, &settings.hotkeys, false).unwrap();

    let ours = |action: &HotkeyAction| action.is_for_listening();
    assert!(!hotkeys::actions(true).any(|action| ours(&action)));
    let listed = hotkeys::status(&core, &settings.hotkeys).unwrap().bindings;
    assert!(!listed.iter().any(|row| ours(&row.action)));
    assert!(host.is_shortcut_registered("Ctrl+Alt+F".parse().unwrap()));
    for key in LISTENING_KEYS {
        assert!(!host.is_shortcut_registered(key.parse().unwrap()), "{key}");
    }

    core.listening().start(&core);
    core.listening().toggle();
    let opened = |call: &HostCall| matches!(call, HostCall::OpenDashboard(_));
    assert!(!host.calls().iter().any(opened), "no setup is opened");
    core.listening().someone_is_here();
    assert!(core.listening().status().is_none());
    assert!(core.listening().question().is_none());
    assert_eq!(threads_of_listening(), 0);
    assert!(!cache.join("ambient").exists());
    core.shutdown();
}
