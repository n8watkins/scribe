//! All-day listening is in the app, and nothing of it is on before its setup:
//! nothing listens, nothing is stored, and what the user had stays as it was.
//! Here the crate is built as it is for the app, unlike in its own tests. No
//! test here may finish the setup: that would open the real microphone.

use std::sync::Arc;

use scribe_core::{
    backend::BackendState,
    core::{Core, CoreCell, CoreParts},
    data_hygiene::DataDirs,
    db::Database,
    dictation_worker::DictationWorker,
    events::CoreEvent,
    host::{Flavor, Host, HostCall, RecordingHost},
    hotkeys::{self, HotkeyAction, HotkeyRuntimeState},
    note_sync::NoteSyncWorker,
    paths::Paths,
    replacements_file::ReplacementStore,
    settings::{AppSettings, HotkeySettings},
    speech_engine,
    whisper_server::WarmTranscriber,
};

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

/// The settings as a Scribe without all-day listening stored them, with a key
/// of the user's own on Ctrl+Alt+L, which Scribe would now pick for listening.
fn older_settings() -> serde_json::Value {
    let mut settings = serde_json::to_value(AppSettings {
        hotkeys: HotkeySettings {
            discard_dictation: "Ctrl+Alt+L".into(),
            paste_last_audio: Some("Ctrl+Alt+A".into()),
            paste_last_note: Some(String::new()),
            ..HotkeySettings::default()
        },
        theme: "daylight".into(),
        ..AppSettings::default()
    })
    .unwrap();
    without_listening(&mut settings);
    settings
}

/// Takes away what a Scribe without all-day listening never stored.
fn without_listening(settings: &mut serde_json::Value) {
    let ours = |name: &String| {
        let name = name.to_lowercase();
        let parts = ["listening", "timeline", "lastminutes", "callsask"];
        parts.iter().any(|part| name.contains(part))
    };
    let all = settings.as_object_mut().unwrap();
    all.retain(|name, _| !ours(name));
    let hotkeys = all["hotkeys"].as_object_mut().unwrap();
    hotkeys.retain(|name, _| !ours(name));
}

/// An update of a Scribe without all-day listening, which nobody set up since.
/// Every setting is as it was, the user's keys are theirs, and of the new two
/// one stays without a shortcut because its keys are taken. No engine opens: no
/// thread, no folder, nothing for the shell to show, and so nothing that asks
/// Windows about the lock, sleep or who has the microphone. The keys it lists
/// are not registered, so other apps keep them.
#[test]
fn before_the_setup_an_update_changes_nothing() {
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

    let older = older_settings();
    let mut settings: AppSettings = serde_json::from_value(older.clone()).unwrap();
    assert!(!settings.listening_set_up);
    let db = Database::open(data.join("scribe.sqlite3")).unwrap();
    db.save_settings(&settings).unwrap();
    // As the native app starts.
    if hotkeys::give_new_keys(&mut settings.hotkeys, shared.as_ref(), false) {
        db.save_given_keys(&settings).unwrap();
    }
    let settings = db.get_settings().unwrap();
    let mut stored = serde_json::to_value(&settings).unwrap();
    without_listening(&mut stored);
    assert_eq!(stored, older);
    // Only Windows tells what the user's keyboards type, so only there are
    // keys given.
    let given = |key: &str| cfg!(windows).then(|| key.to_string());
    assert_eq!(settings.hotkeys.toggle_listening, given(""));
    let delete = given("Ctrl+Alt+Backspace");
    assert_eq!(settings.hotkeys.delete_last_minutes, delete);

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

    let listed = hotkeys::status(&core, &settings.hotkeys).unwrap().bindings;
    let shortcut = |action| {
        let row = listed.iter().find(|row| row.action == action);
        row.expect("it is listed").shortcut.as_str()
    };
    assert_eq!(shortcut(HotkeyAction::DiscardDictation), "Ctrl+Alt+L");
    assert_eq!(shortcut(HotkeyAction::ToggleListening), "");
    assert_eq!(
        shortcut(HotkeyAction::DeleteLastMinutes),
        delete.unwrap_or_default()
    );
    // Listed, but left to other apps until it is set up. (Ctrl+Alt+L is the
    // user's own here.)
    let row = listed
        .iter()
        .find(|row| row.action == HotkeyAction::DeleteLastMinutes);
    let why = row.expect("it is listed").disabled_reason.as_deref();
    assert_eq!(why, Some(hotkeys::LISTENING_NOT_SET_UP));
    let backspace = "Ctrl+Alt+Backspace".parse().unwrap();
    assert!(!host.is_shortcut_registered(backspace));
    assert!(host.is_shortcut_registered("Ctrl+Alt+L".parse().unwrap()));

    core.listening().start(&core);
    core.listening().someone_is_here();
    let nothing_is_on = || {
        assert!(core.listening().status().is_none());
        assert!(core.listening().question().is_none());
        assert!(core.listening().shown().is_none());
        let told = |event: &CoreEvent| matches!(event, CoreEvent::Listening(Some(_)));
        assert!(!host.events().iter().any(told), "no mark, card or menu");
        assert_eq!(threads_of_listening(), 0);
        assert!(!cache.join("ambient").exists());
    };
    nothing_is_on();
    let opened = |call: &HostCall| matches!(call, HostCall::OpenDashboard(_));
    assert!(!host.calls().iter().any(opened), "no window by itself");

    core.listening().toggle();
    assert!(!host.calls().iter().any(opened), "nothing to turn on");
    nothing_is_on();
    let after = core.backend().db().unwrap().get_settings().unwrap();
    assert_eq!(after, settings);
    core.shutdown();
}
