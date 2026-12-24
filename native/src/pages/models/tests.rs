use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use scribe_core::{
    app_state::{AppStateSnapshot, AppStatus},
    error::CommandError,
    events::CoreEvent,
    models::ModelStatus,
    settings::AppSettings,
    speech_engine::LoadState,
};

use super::engine::{Change, ModelsEngine, ModelsSettings};
use super::fixtures::{FixtureModels, engine_status, models_for};
use super::model::{self, ListRead, ModelsModel, Pill};
use super::{ModelsController, WeakModels};
use crate::pages::settings_sync::pause::{Pause, stopped};

/// A page on a fixture whose events reach the page that is open, as the
/// window routes the engine's events.
struct Page {
    engine: Arc<FixtureModels>,
    open: Arc<Mutex<Option<WeakModels>>>,
}

impl Page {
    fn new() -> Self {
        let open: Arc<Mutex<Option<WeakModels>>> = Arc::default();
        let route = open.clone();
        let engine = Arc::new(FixtureModels::new(None).with_emit(move |event| {
            let page = route.lock().unwrap().as_ref().and_then(WeakModels::upgrade);
            if let Some(page) = page {
                page.on_event(event);
            }
        }));
        Self { engine, open }
    }

    /// Opens the page (a new controller, as the window builds one).
    fn open(&self) -> ModelsController {
        let page = ModelsController::new(self.engine.clone(), false);
        *self.open.lock().unwrap() = Some(page.downgrade());
        page.start();
        page.wait_idle();
        page
    }

    fn close(&self, page: ModelsController) {
        *self.open.lock().unwrap() = None;
        drop(page);
    }
}

/// Waits (with a deadline) until `done` holds for the page's model.
fn until(page: &ModelsController, what: &str, done: impl Fn(&ModelsModel) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(&page.model()) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Waits (with a deadline) until `done` holds.
fn until_true(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn row<'a>(view: &'a model::View, id: &str) -> &'a model::Row {
    view.rows
        .iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("no row {id}"))
}

#[test]
fn every_change_names_a_stored_setting() {
    // The engine rejects a key that is not a setting, so each must merge
    // and come back as the page shows it.
    let changes = [
        Change::Language("de".into()),
        Change::Language("auto".into()),
        Change::Translate(true),
        Change::Gpu(false),
        Change::GpuDevice(Some(1)),
        Change::GpuDevice(None),
        Change::KeepWhisperLoaded(false),
        Change::KeepParakeetLoaded(false),
        Change::UnloadAfter(15),
        Change::DismissSuggestion,
    ];
    let start = AppSettings {
        gpu_device_index: Some(0),
        ..AppSettings::default()
    };
    for change in changes {
        let merged = scribe_core::settings_store::merge_patch(&start, &change.patch())
            .unwrap_or_else(|e| panic!("{}: {}", change.describe(), e.message));
        assert_eq!(
            ModelsSettings::from_settings(&merged),
            ModelsSettings::from_settings(&start).with(&change),
            "{}",
            change.describe()
        );
    }
}

#[test]
fn the_words_are_todays() {
    assert_eq!(model::disk_used_label(0), "0 MiB");
    assert_eq!(model::disk_used_label(3 * 189_000_000), "541 MiB");
    assert_eq!(model::disk_used_label(1024 * 1024 * 1024), "1 GiB");
    assert_eq!(model::disk_used_label(1_610_612_736), "1.5 GiB");
    assert_eq!(model::disk_used_label(10), "1 MiB");
    assert_eq!(model::status_pill(ModelStatus::Downloaded), None);
    assert_eq!(
        model::status_pill(ModelStatus::Failed),
        Some(("Failed", Pill::Error))
    );
    assert_eq!(
        model::guide("small.en-q5_1", scribe_core::models::EngineKind::Whisper),
        Some((3, 3, true))
    );
    assert_eq!(
        model::guide("large-v3-turbo", scribe_core::models::EngineKind::Whisper),
        Some((5, 1, false))
    );
    assert_eq!(
        model::guide("odd", scribe_core::models::EngineKind::Whisper),
        None
    );
    let status = engine_status("small.en-q5_1", true);
    assert_eq!(
        model::engine_state_label(&status),
        "Loaded · 412 MB RAM · 808 MB graphics memory"
    );
    // On, the words say what On does, then what turning it off would.
    assert_eq!(
        model::keep_loaded_caveat(&status),
        "Dictation starts at once. Turning this off frees about 412 MB of RAM and 808 MB of graphics memory while you're not dictating, but the first dictation after a pause can take up to 1.4 s longer."
    );
    // Off, what Off does.
    assert_eq!(
        model::keep_loaded_caveat(&engine_status("small.en-q5_1", false)),
        "The model is unloaded while you're not dictating, which frees about 412 MB of RAM and 808 MB of graphics memory. The first dictation after a pause can take up to 1.4 s longer."
    );
    // Before anything was measured.
    for (keep, words) in [
        (
            true,
            "Dictation starts at once. Turning this off frees the model's memory while you're not dictating, but the first dictation after a pause takes longer while the model loads.",
        ),
        (
            false,
            "The model is unloaded while you're not dictating, which frees its memory. The first dictation after a pause takes longer while the model loads.",
        ),
    ] {
        let mut new = engine_status("small.en-q5_1", keep);
        new.measured = None;
        new.memory = None;
        assert_eq!(model::keep_loaded_caveat(&new), words);
    }
    assert!(model::keep_loaded_more(&status).starts_with("Windows also sets aside 1.2 GB for it"));
    let mut per = status.clone();
    per.state = LoadState::PerDictation;
    assert_eq!(model::keep_loaded_more(&per), "");
    assert_eq!(model::language_options()[0], "Auto-detect");
    assert_eq!(model::language_code(0).as_deref(), Some("auto"));
    assert_eq!(model::language_index("en"), 1);
    assert_eq!(
        model::unload_options(),
        ["1 minute", "5 minutes", "15 minutes"]
    );
    // A refused command is shown through the shell's friendly texts.
    let mut m = ModelsModel::default();
    m.ended(
        "x",
        Err(CommandError::new("model_download_failed", "raw path")),
    );
    assert_eq!(
        m.error.as_deref(),
        Some("Model download failed. Check your connection and retry the download.")
    );
    m.ended("x", Err(CommandError::new("other", "As said.")));
    assert_eq!(m.error.as_deref(), Some("As said."));
}

#[test]
fn the_page_opens_on_the_engines_state() {
    let page = Page::new();
    let p = page.open();
    until(&p, "the probe", |m| !m.gpu.probing);
    let view = p.model().view();
    assert_eq!(view.active_name, "Small English Q5_1");
    // The engine's status is about the active model: its state shows.
    assert_eq!(
        view.engine_line,
        "Loaded · 412 MB RAM · 808 MB graphics memory"
    );
    assert_eq!(view.storage, "541 MiB");
    assert_eq!(view.storage_count, "3 models downloaded");
    assert!(view.keep.as_ref().is_some_and(|k| k.on));
    assert_eq!(view.unload, None, "hidden while the model is kept loaded");
    assert!(!view.catalog_open, "closed while a model is downloaded");
    assert_eq!(view.catalog_meta, "3 of 11 downloaded");
    // Downloaded models first, in the catalog's order.
    let order: Vec<&str> = view.rows.iter().take(3).map(|r| r.id.as_str()).collect();
    assert_eq!(order, ["base.en", "small.en-q5_1", "large-v3-turbo-q5_0"]);
    let active = row(&view, "small.en-q5_1");
    assert!(active.selected && !active.can_select && active.show_delete);
    assert_eq!(
        active.sub,
        "181 MiB · English-only · ggml-small.en-q5_1.bin"
    );
    assert!(row(&view, "base.en").can_select);
    let tiny = row(&view, "tiny.en");
    assert!(tiny.show_download && !tiny.can_select && !tiny.show_delete);
    assert_eq!(view.gpu_badge, ("GPU".to_string(), Pill::Ready));
    assert_eq!(
        view.gpu_line,
        "Detected: AMD Radeon RX 7800 XT, AMD Radeon(TM) Graphics"
    );
    assert_eq!(
        view.gpu_devices,
        [
            "Automatic",
            "AMD Radeon RX 7800 XT",
            "AMD Radeon(TM) Graphics (integrated)"
        ]
    );
}

#[test]
fn nothing_downloaded_opens_the_catalog_once() {
    let page = Page::new();
    page.engine.set_scene("none", Some("small.en-q5_1"));
    let p = page.open();
    let view = p.model().view();
    assert!(view.catalog_open);
    assert_eq!(view.engine_line, "Download this model to use it");
    assert_eq!(view.storage_count, "0 models downloaded");
    // Closed by hand, a refresh leaves it closed.
    p.toggle_catalog();
    p.refresh();
    p.wait_idle();
    assert!(!p.model().view().catalog_open);
}

#[test]
fn a_download_shows_its_progress_and_survives_the_page_closing() {
    let page = Page::new();
    page.engine.hold("download tiny.en");
    let p = page.open();
    p.download("tiny.en");
    until(&p, "downloading", |m| {
        m.view()
            .rows
            .iter()
            .any(|r| r.id == "tiny.en" && r.downloading)
    });
    let view = p.model().view();
    let tiny = row(&view, "tiny.en");
    assert!(
        tiny.show_cancel && !tiny.show_download && !tiny.busy,
        "Cancel works at once"
    );
    assert_eq!(tiny.pill, Some(("Downloading".to_string(), Pill::Pending)));
    assert!(
        !tiny.can_select,
        "a model still downloading is never offered"
    );

    // The page closes; the download goes on.
    page.close(p);
    page.engine.release("download tiny.en");
    until_true("the download's end", || {
        page.engine.status_of("tiny.en") == Some(ModelStatus::Downloaded)
    });
    let p = page.open();
    let view = p.model().view();
    let tiny = row(&view, "tiny.en");
    assert!(tiny.can_select && tiny.show_delete && !tiny.downloading);
    assert_eq!(view.storage_count, "4 models downloaded");
}

#[test]
fn a_page_opened_during_a_download_follows_it() {
    let page = Page::new();
    page.engine.hold("download tiny.en");
    let first = page.open();
    first.download("tiny.en");
    until_true("the download", || page.engine.is_downloading("tiny.en"));
    page.close(first);
    let p = page.open();
    assert!(
        row(&p.model().view(), "tiny.en").downloading,
        "listed as downloading"
    );
    page.engine.release("download tiny.en");
    until(&p, "the end", |m| {
        m.view()
            .rows
            .iter()
            .any(|r| r.id == "tiny.en" && r.can_select)
    });
}

#[test]
fn cancel_really_stops_the_download_and_leaves_no_model() {
    let page = Page::new();
    page.engine.hold("download tiny.en");
    let p = page.open();
    p.download("tiny.en");
    until_true("the download", || page.engine.is_downloading("tiny.en"));
    until(&p, "Cancel", |m| row(&m.view(), "tiny.en").show_cancel);
    p.cancel("tiny.en");
    until_true("the cancel", || {
        page.engine.calls().contains(&"cancel tiny.en".to_string())
    });
    page.engine.release("download tiny.en");
    until_true("the stop", || !page.engine.is_downloading("tiny.en"));
    until(&p, "the row back", |m| {
        let view = m.view();
        let tiny = row(&view, "tiny.en");
        tiny.show_download && !tiny.downloading
    });
    assert_eq!(
        page.engine.status_of("tiny.en"),
        Some(ModelStatus::NotDownloaded)
    );
    let view = p.model().view();
    assert!(!row(&view, "tiny.en").can_select);
    // The user's own Cancel is no error, as today's (since #262).
    assert_eq!(view.error, "");
    assert_eq!(view.storage_count, "3 models downloaded");
}

#[test]
fn a_list_read_before_the_download_stopped_does_not_bring_it_back() {
    // Cancel reads the list on its own thread while the download still
    // winds down, so its list says Downloading; the answer comes only after
    // the lists read once the download had stopped.
    let page = Page::new();
    page.engine.hold("download tiny.en");
    let engine = Arc::new(Meddled::new(page.engine.clone(), &[]));
    let p = ModelsController::new(engine.clone(), false);
    *page.open.lock().unwrap() = Some(p.downgrade());
    p.start();
    p.wait_idle();
    p.download("tiny.en");
    until(&p, "Cancel", |m| row(&m.view(), "tiny.en").show_cancel);
    let (cancel_read, answer_cancel) = engine.listed.arm();
    p.cancel("tiny.en");
    stopped(&cancel_read);

    // The download stops: its event's refresh and its own command each read
    // the list and show it.
    page.engine.release("download tiny.en");
    until(&p, "the download's own answer", |m| m.busy.is_none());
    p.wait_idle();
    assert!(row(&p.model().view(), "tiny.en").show_download);

    // Now the older list arrives, the only answer still out.
    let (changed, change) = mpsc::channel();
    p.on_change(move || {
        let _ = changed.send(());
    });
    answer_cancel.send(()).unwrap();
    change
        .recv_timeout(Duration::from_secs(10))
        .expect("the cancel's answer");
    let view = p.model().view();
    let tiny = row(&view, "tiny.en");
    assert!(
        tiny.show_download && !tiny.downloading && !tiny.busy,
        "the row went back to Downloading"
    );
    assert_eq!(view.error, "");
    assert!(!view.loading);
}

#[test]
fn a_refresh_that_waited_its_turn_still_counts_as_the_newer_read() {
    // Refresh is asked for first but reads last: what counts is when a list
    // is read, not when it was asked for.
    let page = Page::new();
    let p = page.open();
    page.engine.hold("set");
    p.set(Change::Translate(true));
    p.refresh();
    p.cancel("tiny.en");
    until(&p, "the cancel", |m| m.busy.is_none());
    // The same model stays selected, so the save asks for no list of its own.
    page.engine.set_scene("none", Some("small.en-q5_1"));
    page.engine.release("set");
    p.wait_idle();
    let view = p.model().view();
    assert_eq!(view.storage_count, "0 models downloaded");
    assert!(!view.loading);
}

#[test]
fn an_older_list_never_replaces_a_newer_one() {
    let list = |scene: &str| Ok(models_for(scene, None));
    let failed = || Err(CommandError::new("fixture_failure", "No list."));
    let downloaded = |m: &ModelsModel| m.view().storage_count;
    let listed = |m: &mut ModelsModel, number, answer| {
        m.loading = true;
        m.listed(ListRead { number, answer });
        assert!(
            !m.loading,
            "no answer, a dropped one included, leaves it on"
        );
    };

    // An older list, or an older failure, after a newer list: dropped.
    let mut m = ModelsModel::default();
    listed(&mut m, 2, list("models"));
    listed(&mut m, 1, list("none"));
    assert_eq!(downloaded(&m), "3 models downloaded");
    listed(&mut m, 1, failed());
    assert_eq!(m.error, None, "the list shown is newer than the failure");
    listed(&mut m, 3, list("none"));
    assert_eq!(downloaded(&m), "0 models downloaded");

    // A newer read that failed says so and hides no list: neither the one
    // shown nor an older one still on its way.
    let mut m = ModelsModel::default();
    listed(&mut m, 2, failed());
    listed(&mut m, 1, list("models"));
    assert_eq!(downloaded(&m), "3 models downloaded");
    assert_eq!(m.error.as_deref(), Some("No list."));
    listed(&mut m, 3, failed());
    assert_eq!(downloaded(&m), "3 models downloaded");
}

#[test]
fn a_cancelled_download_shows_nothing_and_a_failed_one_says_why() {
    let mut m = ModelsModel::default();
    m.begin("tiny.en");
    m.ended(
        "tiny.en",
        Err(CommandError::new(
            "model_download_cancelled",
            "Download for Tiny English was cancelled.",
        )),
    );
    assert_eq!(m.view().error, "", "the user's own Cancel is no error");
    m.begin("tiny.en");
    m.ended(
        "tiny.en",
        Err(CommandError::new(
            "model_download_failed",
            "Could not download the model.",
        )),
    );
    assert_ne!(m.view().error, "", "a real failure still says why");
}

#[test]
fn a_failed_download_says_why_and_retries() {
    let page = Page::new();
    page.engine.fail_download("tiny.en");
    let p = page.open();
    p.download("tiny.en");
    until(&p, "the failure", |m| row(&m.view(), "tiny.en").show_retry);
    let view = p.model().view();
    assert_eq!(
        view.error,
        "The downloaded model failed verification. Delete it and retry the download."
    );
    let tiny = row(&view, "tiny.en");
    assert_eq!(tiny.pill, Some(("Failed".to_string(), Pill::Error)));
    assert!(!tiny.can_select && !tiny.show_download);
    p.retry("tiny.en");
    until(&p, "the retry", |m| row(&m.view(), "tiny.en").can_select);
    assert!(page.engine.calls().contains(&"retry tiny.en".to_string()));
}

#[test]
fn a_held_command_holds_up_nothing_else() {
    let page = Page::new();
    page.engine.hold("select");
    page.engine.hold("open-folder");
    let p = page.open();
    p.select("base.en");
    p.open_folder();
    // The page's own thread still answers: a save and a refresh.
    p.set(Change::Translate(true));
    p.wait_idle();
    assert!(page.engine.stored().translate);
    p.refresh();
    p.wait_idle();
    assert!(!p.model().loading);
    assert!(
        row(&p.model().view(), "base.en").busy,
        "the chosen row waits"
    );
    page.engine.release("select");
    page.engine.release("open-folder");
    until(&p, "the selection", |m| {
        m.view().active_name == "Base English"
    });
}

#[test]
fn the_gpu_probe_runs_on_its_own_thread() {
    let page = Page::new();
    page.engine.hold("probe");
    let p = page.open();
    let view = p.model().view();
    assert_eq!(view.active_name, "Small English Q5_1", "the page opened");
    assert_eq!(view.gpu_badge, ("Detecting".to_string(), Pill::Pending));
    assert_eq!(view.gpu_line, "Detecting your graphics card...");
    page.engine.release("probe");
    until(&p, "the probe", |m| !m.gpu.probing);
}

#[test]
fn saves_queued_when_the_page_closes_still_arrive() {
    let page = Page::new();
    page.engine.hold("models");
    let p = ModelsController::new(page.engine.clone(), false);
    p.start();
    // Behind the held list: the save waits its turn on the page's thread.
    p.set(Change::Gpu(false));
    drop(p);
    page.engine.release("models");
    until_true("the save", || !page.engine.stored().gpu);
}

#[test]
fn a_refused_save_rolls_back_and_says_why() {
    let page = Page::new();
    // The GPU probe answers on its own thread while the save is on its way
    // (it did on Windows' runner): the failure is still the save's.
    page.engine.hold("probe");
    let p = page.open();
    page.engine.hold("set");
    p.set(Change::Language("de".into()));
    assert_eq!(p.model().settings.language, "de", "shown at once");
    assert!(p.model().saving);
    page.engine.fail_next("set", "Could not save the settings.");
    page.engine.release("probe");
    until(&p, "the probe", |m| !m.gpu.probing);
    page.engine.release("set");
    p.wait_idle();
    let m = p.model();
    assert_eq!(m.settings.language, "en");
    assert_eq!(m.view().save_error, "Could not save the settings.");
    // The next save clears it.
    p.set(Change::Translate(true));
    p.wait_idle();
    assert_eq!(p.model().view().save_error, "");
}

#[test]
fn deleting_asks_in_todays_words_and_clears_the_selection() {
    let page = Page::new();
    let p = page.open();
    let confirm = super::show::delete_confirm(&p.model(), "small.en-q5_1").unwrap();
    assert_eq!(confirm.title, "Delete Small English Q5_1?");
    assert_eq!(
        confirm.message,
        "This frees 181 MiB on this device. You can download it again any time. It's the model Scribe uses now, so pick another one before dictating."
    );
    assert_eq!(confirm.confirm, "Delete model");
    let other = super::show::delete_confirm(&p.model(), "base.en").unwrap();
    assert_eq!(
        other.message,
        "This frees 142 MiB on this device. You can download it again any time."
    );

    page.engine.hold("delete");
    let closed = Arc::new(Mutex::new(false));
    let flag = closed.clone();
    p.delete("small.en-q5_1", move || *flag.lock().unwrap() = true);
    assert!(row(&p.model().view(), "small.en-q5_1").busy);
    assert!(!*closed.lock().unwrap(), "the dialog waits for the delete");
    page.engine.release("delete");
    until_true("the dialog closing", || *closed.lock().unwrap());
    let view = p.model().view();
    assert_eq!(view.active_name, "No model selected");
    assert_eq!(view.engine_line, "Select a downloaded model below");
    assert!(row(&view, "small.en-q5_1").show_download);
}

#[test]
fn the_suggestion_switches_to_small_english() {
    let page = Page::new();
    page.engine.set_scene("models", Some("base.en"));
    let mut settings = page.engine.stored();
    settings.selected_model_id = Some("base.en".into());
    page.engine.set_settings(settings);
    let p = page.open();
    let suggestion = p.model().view().suggestion.expect("a suggestion");
    assert_eq!(
        suggestion.text,
        "More accurate than Base English, a 181 MiB download."
    );
    assert_eq!(suggestion.accept, "Switch to Small English");
    assert_eq!(suggestion.keep, "Keep Base English");
    p.accept_suggestion();
    until(&p, "the switch", |m| {
        m.view().active_name == "Small English Q5_1"
    });
    assert!(page.engine.stored().suggestion_dismissed);
    assert!(p.model().view().suggestion.is_none());
}

#[test]
fn keeping_the_model_during_a_save_is_saved_after_it() {
    let page = Page::new();
    page.engine.set_scene("models", Some("base.en"));
    let mut settings = page.engine.stored();
    settings.selected_model_id = Some("base.en".into());
    page.engine.set_settings(settings);
    let p = page.open();
    assert!(p.model().view().suggestion.is_some());
    page.engine.hold("set");
    p.set(Change::Gpu(false));
    assert!(p.model().saving);
    // "Keep Base English" stays enabled while the save runs.
    p.dismiss_suggestion();
    assert!(p.model().view().suggestion.is_none(), "hidden at once");
    page.engine.release("set");
    until_true("the dismissal saved", || {
        page.engine.stored().suggestion_dismissed
    });
    p.wait_idle();
    let m = p.model();
    assert!(!m.saving && !m.dismiss_waits);
    assert!(!page.engine.stored().gpu);
    assert!(m.view().suggestion.is_none());
}

#[test]
fn the_dictation_state_and_the_engine_status_follow_events() {
    let page = Page::new();
    let p = page.open();
    assert!(!p.model().view().dictating);
    p.on_event(&CoreEvent::AppState(AppStateSnapshot {
        status: AppStatus::Transcribing,
        error: None,
        updated_at: chrono::Utc::now(),
    }));
    assert!(p.model().view().dictating);
    let mut status = engine_status("small.en-q5_1", false);
    status.state = LoadState::NotLoaded;
    p.on_event(&CoreEvent::EngineStatus(status));
    let view = p.model().view();
    assert_eq!(view.engine_line, "Not loaded, loads on next dictation");
    assert_eq!(
        view.unload,
        Some(0),
        "shown once the model is not kept loaded"
    );
}

#[test]
fn parakeet_detects_the_language() {
    let page = Page::new();
    page.engine
        .set_scene("parakeet", Some(scribe_core::models::PARAKEET_V3_ID));
    let p = page.open();
    let view = p.model().view();
    assert!(view.parakeet);
    let parakeet = row(&view, scribe_core::models::PARAKEET_V3_ID);
    assert_eq!(parakeet.license, "CC BY 4.0");
    assert_eq!(
        parakeet.support[0],
        ("Custom words (not used)".to_string(), false)
    );
    assert!(parakeet.sub.contains("25 European languages"));
    p.open_license(scribe_core::models::PARAKEET_V3_ID);
    until_true("the link", || {
        page.engine
            .calls()
            .contains(&"open-link https://creativecommons.org/licenses/by/4.0/".to_string())
    });
}

#[test]
fn an_english_only_model_warns_about_other_languages() {
    let page = Page::new();
    let p = page.open();
    assert!(!p.model().view().multilingual_notice);
    p.set(Change::Language("auto".into()));
    p.wait_idle();
    assert!(p.model().view().multilingual_notice);
}

fn settings(language: &str, translate: bool) -> ModelsSettings {
    ModelsSettings {
        selected_model_id: Some("small.en-q5_1".into()),
        language: language.into(),
        translate,
        ..ModelsSettings::default()
    }
}

#[test]
fn another_windows_save_during_ours_is_not_undone_by_our_answer() {
    // pages::settings_sync: the engine announced the other window's save
    // after ours was stored, so our answer is older than that event.
    let mut m = ModelsModel::default();
    assert!(!m.loaded(settings("en", false), m.heard()));
    let save = m.change(Change::Language("de".into())).expect("a save");
    assert!(!m.follow(settings("de", true)), "kept while our save runs");
    assert_eq!(m.settings.language, "de");
    assert!(!m.settings.translate, "not shown yet");
    let saved = m.saved(save, Ok(settings("de", false)));
    assert_eq!(saved.next, None);
    assert!(!saved.read_again);
    assert!(m.settings.translate, "the other window's save stays");
}

#[test]
fn a_read_older_than_an_event_is_not_shown() {
    let mut m = ModelsModel::default();
    let asked = m.heard();
    m.follow(settings("fr", true));
    assert!(!m.loaded(settings("en", false), asked));
    assert_eq!(m.settings.language, "fr");
}

#[test]
fn a_read_dropped_for_a_refused_save_is_made_again() {
    let mut m = ModelsModel::default();
    let asked = m.heard();
    let save = m.change(Change::Translate(true)).expect("a save");
    // The page's first read comes back while the save runs.
    m.loaded(settings("fr", false), asked);
    let saved = m.saved(save, Err(CommandError::new("fixture_failure", "No.")));
    assert!(saved.read_again, "nothing shown came from the engine");
    assert!(!m.settings.translate, "rolled back");
}

#[test]
fn the_page_reads_the_settings_again_after_a_refused_save() {
    // The same through the page: the switch is flipped while the page's
    // first read is out, so the read comes back during the save and is not
    // shown; the save is refused, so the page reads the settings again.
    let page = Page::new();
    page.engine.set_settings(settings("fr", false));
    page.engine.hold("settings");
    let p = ModelsController::new(page.engine.clone(), false);
    p.start();
    // The save queues behind the held read on the page's thread.
    page.engine.fail_next("set", "No.");
    p.set(Change::Translate(true));
    assert!(p.model().saving);
    page.engine.release("settings");
    until(&p, "the second read", |m| m.settings.language == "fr");
    p.wait_idle();
    let reads = page
        .engine
        .calls()
        .iter()
        .filter(|c| c.as_str() == "settings")
        .count();
    assert_eq!(reads, 2, "{:?}", page.engine.calls());
    assert!(!p.model().settings.translate, "rolled back");
}

/// The fixture, but the first of each call named in `panics` panics, and a
/// list can be stopped between its read and its answer (`listed`).
struct Meddled {
    engine: Arc<FixtureModels>,
    panics: Mutex<Vec<&'static str>>,
    listed: Pause,
}

impl Meddled {
    fn new(engine: Arc<FixtureModels>, panics: &[&'static str]) -> Self {
        Self {
            engine,
            panics: Mutex::new(panics.to_vec()),
            listed: Pause::default(),
        }
    }

    fn once(&self, what: &'static str) {
        let mut panics = self.panics.lock().unwrap();
        if let Some(at) = panics.iter().position(|p| *p == what) {
            panics.remove(at);
            drop(panics);
            panic!("a test panic in {what}");
        }
    }
}

impl ModelsEngine for Meddled {
    fn settings(&self) -> Result<ModelsSettings, CommandError> {
        self.engine.settings()
    }
    fn change(&self, change: &Change) -> Result<ModelsSettings, CommandError> {
        self.once("change");
        self.engine.change(change)
    }
    fn models(&self) -> Result<Vec<scribe_core::models::ModelInfo>, CommandError> {
        let read = self.engine.models();
        self.listed.here();
        read
    }
    fn download(&self, id: &str) -> Result<scribe_core::models::ModelInfo, CommandError> {
        self.engine.download(id)
    }
    fn retry(&self, id: &str) -> Result<scribe_core::models::ModelInfo, CommandError> {
        self.engine.retry(id)
    }
    fn cancel(&self, id: &str) -> Result<(), CommandError> {
        self.engine.cancel(id)
    }
    fn delete(&self, id: &str) -> Result<scribe_core::models::ModelInfo, CommandError> {
        self.engine.delete(id)
    }
    fn select(&self, id: &str) -> Result<scribe_core::models::ModelInfo, CommandError> {
        self.once("select");
        self.engine.select(id)
    }
    fn open_folder(&self) -> Result<(), CommandError> {
        self.engine.open_folder()
    }
    fn engine_status(&self) -> Result<scribe_core::speech_engine::EngineStatus, CommandError> {
        self.engine.engine_status()
    }
    fn probe_gpu(&self) -> scribe_core::gpu::GpuProbe {
        self.engine.probe_gpu()
    }
    fn open_link(&self, url: &str) -> Result<(), CommandError> {
        self.engine.open_link(url)
    }
}

#[test]
fn a_panicking_engine_call_ends_its_job_and_the_page_goes_on() {
    let fixture = Arc::new(FixtureModels::new(None));
    let p = ModelsController::new(
        Arc::new(Meddled::new(fixture.clone(), &["change", "select"])),
        false,
    );
    p.start();
    p.wait_idle();
    // A save that panicked rolls back and says something went wrong.
    p.set(Change::Language("de".into()));
    p.wait_idle();
    let m = p.model();
    assert!(!m.saving, "the save ended");
    assert_eq!(m.settings.language, "en", "rolled back");
    assert_eq!(
        m.view().save_error,
        crate::friendly_error::NOTHING_TO_SHOW,
        "said"
    );
    // The page's thread lives on: the next save is stored.
    p.set(Change::Translate(true));
    p.wait_idle();
    assert!(fixture.stored().translate);
    // A selection that panicked stops its row waiting.
    p.select("base.en");
    until(&p, "the row", |m| m.busy.is_none() && m.error.is_some());
    p.select("base.en");
    until_true("the selection", || {
        fixture.stored().selected_model_id.as_deref() == Some("base.en")
    });
}

#[test]
fn calls_heard_at_once_on_two_threads_keep_a_line_each() {
    // A download, the probe and a list reach the fixture on threads of
    // their own; the proof reads its journal line by line.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models-calls.txt");
    let fixture = Arc::new(FixtureModels::new(Some(path.clone())));
    let threads: Vec<_> = (0..2)
        .map(|n| {
            let fixture = fixture.clone();
            std::thread::spawn(move || {
                for _ in 0..500 {
                    if n == 0 {
                        let _ = fixture.models();
                    } else {
                        let _ = fixture.probe_gpu();
                    }
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let journal = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = journal.lines().collect();
    assert_eq!(lines.len(), 1000);
    assert!(
        lines.iter().all(|l| *l == "models" || *l == "probe"),
        "a line ran into another"
    );
    assert_eq!(fixture.calls().len(), 1000);
}
