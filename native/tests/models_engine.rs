//! The Models and language page's real engine (`CoreModels`) on the real
//! engine started headless in a temporary folder, as `main` starts it: the
//! stored settings, a save of each kind read back, the model list, and the
//! answers of the model commands that need no network and start no other
//! program (a selection, a delete and a cancel of a model not on the
//! device, a download of a model that is not in the catalog, a link that is
//! not `https`); then the page itself on the engine. Every call runs under
//! a deadline, so an engine that hangs fails the test instead of holding it
//! up.
//!
//! A real download, "Open models folder" and a license link in the browser
//! reach the network or start another program; the Windows proof
//! (`native/scripts/models.ps1`) drives them on the fixture engine.

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use scribe_core::{core::Core, host::Flavor, models::ModelStatus};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::models::{
        ModelsController,
        engine::{Change, CoreModels, ModelsEngine, ModelsSettings},
    },
    shutdown::EngineShutdown,
    state::ShellState,
};

/// The longest any call may take (the GPU probe looks for a model first).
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

/// Waits, under [`DEADLINE`], until `done` holds.
fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + DEADLINE;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_engine_answers_the_page() {
    let (_dir, core) = started();
    let page = Arc::new(CoreModels(core.clone()));

    // The stored settings: a new data folder's default model.
    const DEFAULT_MODEL: &str = "small.en-q5_1";
    let p = page.clone();
    let settings = within("settings", move || p.settings()).expect("the settings are read");
    assert_eq!(settings.selected_model_id.as_deref(), Some(DEFAULT_MODEL));

    // A save of each kind, its answer the stored settings, read back.
    let saves = [
        Change::Language("fr".into()),
        Change::Translate(!settings.translate),
        Change::Gpu(!settings.gpu),
        Change::GpuDevice(Some(1)),
        Change::GpuDevice(None),
        Change::KeepWhisperLoaded(!settings.keep_whisper_loaded),
        Change::KeepParakeetLoaded(!settings.keep_parakeet_loaded),
        Change::UnloadAfter(15),
        Change::DismissSuggestion,
    ];
    let mut expected: ModelsSettings = settings;
    for change in saves {
        expected = expected.with(&change);
        let p = page.clone();
        let what = change.describe();
        let stored = within("save", move || p.change(&change))
            .unwrap_or_else(|e| panic!("{what}: {}", e.code));
        assert_eq!(stored, expected, "{what}: the answer");
        let p = page.clone();
        let read = within("settings", move || p.settings()).unwrap();
        assert_eq!(read, expected, "{what}: read back");
    }

    // The catalog, with nothing on the device.
    let p = page.clone();
    let models = within("models", move || p.models()).expect("the list is read");
    assert!(models.len() >= 3, "the catalog: {} models", models.len());
    assert!(models.iter().any(|m| m.id == DEFAULT_MODEL));
    assert!(
        models
            .iter()
            .all(|m| m.status == ModelStatus::NotDownloaded),
        "nothing downloaded"
    );

    // A model not on the device cannot be selected; the selection stays.
    let p = page.clone();
    let refused = within("select", move || p.select("base.en"));
    assert!(
        refused.is_err(),
        "a model not on the device is not selected"
    );
    let p = page.clone();
    assert_eq!(
        within("settings", move || p.settings())
            .unwrap()
            .selected_model_id
            .as_deref(),
        Some(DEFAULT_MODEL)
    );

    // A cancel and a delete of a model not on the device answer, and leave
    // it as it was.
    let p = page.clone();
    let _ = within("cancel", move || p.cancel("base.en"));
    let p = page.clone();
    let _ = within("delete", move || p.delete("base.en"));
    let p = page.clone();
    let models = within("models", move || p.models()).unwrap();
    assert_eq!(
        models.iter().find(|m| m.id == "base.en").map(|m| m.status),
        Some(ModelStatus::NotDownloaded)
    );

    // A model that is not in the catalog is refused before any download.
    let p = page.clone();
    assert!(within("download", move || p.download("no-such-model")).is_err());

    // A link that is not https is refused before a browser starts.
    let p = page.clone();
    let link = within("open_link", move || {
        p.open_link("http://example.com/license")
    });
    assert_eq!(link.unwrap_err().code, "open_url_failed");

    // The speech engine's status and the GPU probe answer.
    let p = page.clone();
    within("engine_status", move || p.engine_status()).expect("the status is read");
    let p = page.clone();
    let probe = within("probe_gpu", move || p.probe_gpu());
    if !cfg!(windows) {
        assert!(!probe.probed, "only Windows probes");
    }

    stop(core);
}

#[test]
fn the_page_runs_on_the_real_engine() {
    let (_dir, core) = started();
    let page = ModelsController::new(Arc::new(CoreModels(core.clone())), false);

    // Start: the settings, the list and the probe.
    page.start();
    page.wait_idle();
    until("the list", || {
        let m = page.model();
        !m.loading && !m.models.is_empty()
    });
    until("the probe", || !page.model().gpu.probing);
    let model = page.model();
    assert_eq!(model.error, None);
    assert_eq!(model.save_error, None);
    // Nothing on the device: the catalog opens by itself.
    assert!(model.catalog_open);

    // A change is stored by the engine and shown.
    page.set(Change::Language("de".into()));
    page.wait_idle();
    let stored = core.backend().db().unwrap().get_settings().unwrap();
    assert_eq!(
        serde_json::to_value(stored.language).unwrap(),
        serde_json::json!("de")
    );
    let model = page.model();
    assert_eq!(model.settings.language, "de");
    assert!(!model.saving);
    assert_eq!(model.save_error, None);

    drop(page);
    stop(core);
}
