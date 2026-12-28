use std::sync::Arc;
use std::time::{Duration, Instant};

use scribe_core::{
    app_state::AppStatus, hotkeys::HotkeyAction, settings::AppSettings, settings::GpuAcceleration,
};

use super::HomeController;
use super::engine::{Fix, HomeEngine, Microphone};
use super::fixtures::{FixtureHome, LAST_TEXT};
use super::model::{
    Busy, HINT_CHAR_LIMIT, HomeModel, Resolved, clean_mic_name, format_hotkey, resolve_microphone,
    split_unit,
};
use crate::pages::history::model::Zone;

/// Waits for `done` with a deadline, never a fixed time.
fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::yield_now();
    }
}

fn utc() -> Zone {
    Zone::Fixed(chrono::FixedOffset::east_opt(0).expect("UTC"))
}

fn page(fixture: &Arc<FixtureHome>) -> HomeController {
    let engine: Arc<dyn HomeEngine> = fixture.clone();
    let page = HomeController::with(engine, utc(), Duration::ZERO);
    page.start();
    page.wait_idle();
    page
}

#[test]
fn the_hint_limit_is_the_engines() {
    assert_eq!(HINT_CHAR_LIMIT, scribe_core::prompt_budget::HINT_CHAR_LIMIT);
}

#[test]
fn every_fix_names_a_stored_setting() {
    for fix in [Fix::Microphone("usb".into()), Fix::GpuOn, Fix::LiveOn] {
        let mut settings = AppSettings {
            gpu_acceleration: GpuAcceleration::Off,
            incremental_transcription_enabled: false,
            ..AppSettings::default()
        };
        let (key, value) = fix.patch();
        let mut patch = serde_json::Map::new();
        patch.insert(key.to_string(), value);
        let merged = scribe_core::settings_store::merge_patch(&settings, &patch)
            .unwrap_or_else(|e| panic!("{key}: {}", e.message));
        fix.apply(&mut settings);
        assert_eq!(merged, settings, "{key}");
    }
}

#[test]
fn todays_words() {
    assert_eq!(
        clean_mic_name("Microphone (Realtek(R) Audio)"),
        "Realtek(R) Audio"
    );
    assert_eq!(clean_mic_name("  USB Mic "), "USB Mic");
    assert_eq!(clean_mic_name("Microphone ()"), "Microphone ()");
    assert_eq!(format_hotkey("Backquote"), "~ (tilde)");
    assert_eq!(format_hotkey("Ctrl+Alt+V"), "Ctrl + Alt + V");
    assert_eq!(split_unit("148 wpm"), ("148".into(), "wpm".into()));
    assert_eq!(split_unit("11.8s"), ("11.8".into(), "s".into()));
    assert_eq!(split_unit("48,213"), ("48,213".into(), String::new()));
    assert_eq!(split_unit("None"), ("None".into(), String::new()));
}

#[test]
fn a_missing_saved_microphone_falls_back() {
    let mics = vec![
        Microphone {
            id: "a".into(),
            name: "A".into(),
            is_default: false,
        },
        Microphone {
            id: "b".into(),
            name: "B".into(),
            is_default: true,
        },
    ];
    assert_eq!(resolve_microphone(None, None), Resolved::Loading);
    assert_eq!(resolve_microphone(Some(&[]), Some("a")), Resolved::None);
    let Resolved::Device {
        microphone,
        fell_back,
    } = resolve_microphone(Some(&mics), Some("gone"))
    else {
        panic!("no device");
    };
    assert_eq!((microphone.id.as_str(), fell_back), ("b", true));
    let Resolved::Device { fell_back, .. } = resolve_microphone(Some(&mics), Some("a")) else {
        panic!("no device");
    };
    assert!(!fell_back);
}

#[test]
fn the_page_reads_everything_it_shows() {
    let fixture = Arc::new(FixtureHome::new(None));
    let page = page(&fixture);
    let model = page.model();
    assert!(model.loaded);
    assert_eq!(
        model.last.as_ref().map(|t| t.text.as_str()),
        Some(LAST_TEXT)
    );
    assert!(model.microphones.is_some());
    assert!(model.models.is_some());
    assert!(model.replacements.is_some());
    let cards = model.cards();
    assert_eq!(cards[0].value, "Ready for dictation");
    assert_eq!(cards[1].value, "Realtek(R) Audio");
    assert_eq!(cards[2].value, "Small English Q5_1");
    assert_eq!(cards[3].value, "Insert at cursor");
    // The GPU is on: no probe.
    assert!(!fixture.calls().contains(&"gpu".to_string()));
    for call in [
        "dashboard",
        "models",
        "microphones",
        "engine-status",
        "hotkeys",
        "replacements",
    ] {
        assert!(fixture.calls().contains(&call.to_string()), "{call}");
    }
}

#[test]
fn the_gpu_is_probed_only_while_it_is_off() {
    let fixture = Arc::new(FixtureHome::new(None));
    fixture.set_scene("warnings");
    let page = page(&fixture);
    let gpus = fixture.calls().iter().filter(|c| *c == "gpu").count();
    assert_eq!(gpus, 1);
    let cells = page.model().cells();
    assert_eq!(cells[0].fix.as_ref().map(|f| f.0), Some("Turn on"));
    assert!(cells[0].title.starts_with("AMD Radeon RX 7800 XT"));
    // Once per page opening: turned on and off again, it is not asked again.
    use scribe_core::events::CoreEvent;
    for gpu in [GpuAcceleration::Auto, GpuAcceleration::Off] {
        let mut settings = page.model().settings;
        settings.gpu_acceleration = gpu;
        page.on_event(&CoreEvent::SettingsChanged(settings));
        page.wait_idle();
    }
    let gpus = fixture.calls().iter().filter(|c| *c == "gpu").count();
    assert_eq!(gpus, 1);
}

#[test]
fn a_settings_change_while_a_fix_saves_waits_for_the_saved_settings() {
    use scribe_core::events::CoreEvent;
    let fixture = Arc::new(FixtureHome::new(None));
    fixture.set_scene("warnings");
    let page = page(&fixture);
    fixture.hold("set incrementalTranscriptionEnabled");
    page.fix_cell("live");
    // Another window's change, before the save answers: not taken.
    let mut elsewhere = page.model().settings;
    elsewhere.incremental_transcription_enabled = false;
    elsewhere.vocabulary_prompt = "Invented".into();
    page.on_event(&CoreEvent::SettingsChanged(elsewhere));
    assert!(page.model().settings.incremental_transcription_enabled);
    assert_ne!(page.model().settings.vocabulary_prompt, "Invented");
    // The saved settings come with the answer.
    fixture.release();
    page.wait_idle();
    assert_eq!(page.model().settings, fixture.state().settings);
    assert!(!page.model().saving);
}

#[test]
fn a_failed_fix_rolls_back_and_says_why() {
    let fixture = Arc::new(FixtureHome::new(None));
    fixture.set_scene("warnings");
    let page = page(&fixture);
    fixture.fail_next("set", "The settings could not be saved.");
    // The save is held, so what shows before its answer can be seen.
    fixture.hold("set incrementalTranscriptionEnabled");
    page.fix_cell("live");
    // Shown at once.
    assert!(page.model().settings.incremental_transcription_enabled);
    assert!(page.model().saving);
    fixture.release();
    page.wait_idle();
    let model = page.model();
    assert!(!model.settings.incremental_transcription_enabled);
    assert!(!model.saving);
    assert_eq!(
        model.error.as_deref(),
        Some("The settings could not be saved.")
    );
    // The next action clears it.
    page.fix_cell("live");
    page.wait_idle();
    assert!(page.model().error.is_none());
    assert!(fixture.state().settings.incremental_transcription_enabled);
}

#[test]
fn a_panic_in_the_first_read_shows_refresh_not_a_blank_page() {
    let fixture = Arc::new(FixtureHome::new(None));
    fixture.panic_next("dashboard");
    let page = page(&fixture);
    let model = page.model();
    assert!(!model.loaded);
    assert_eq!(
        model.error.as_deref(),
        Some(crate::friendly_error::NOTHING_TO_SHOW)
    );
    // The page's thread survived: Refresh reads everything.
    page.refresh();
    page.wait_idle();
    let model = page.model();
    assert!(model.loaded);
    assert!(model.error.is_none());
}

#[test]
fn a_panic_in_an_action_ends_it_and_the_page_goes_on() {
    let fixture = Arc::new(FixtureHome::new(None));
    let page = page(&fixture);
    // On a thread of its own.
    fixture.panic_next("copy-last");
    page.copy();
    page.wait_idle();
    let model = page.model();
    assert_eq!(model.busy, None);
    assert_eq!(
        model.error.as_deref(),
        Some(crate::friendly_error::NOTHING_TO_SHOW)
    );
    // On the page's engine thread.
    fixture.panic_next("clear-last");
    page.clear();
    page.wait_idle();
    assert_eq!(page.model().busy, None);
    // Both threads still answer.
    page.copy();
    page.wait_idle();
    let model = page.model();
    assert!(model.error.is_none());
    assert!(model.last_output.is_some());
    page.clear();
    page.wait_idle();
    assert!(page.model().last.is_none());
}

#[test]
fn journal_lines_never_mix() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("home-calls.txt");
    let fixture = Arc::new(FixtureHome::new(Some(path.clone())));
    let threads: Vec<_> = (0..8)
        .map(|n| {
            let fixture = fixture.clone();
            std::thread::spawn(move || {
                for _ in 0..100 {
                    let _ = match n % 4 {
                        0 => fixture.microphones().map(drop),
                        1 => fixture.engine_status().map(drop),
                        2 => fixture.replacements().map(drop),
                        _ => fixture.hotkeys().map(drop),
                    };
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().expect("a writer");
    }
    let journal = std::fs::read_to_string(&path).expect("the journal");
    let lines: Vec<&str> = journal.lines().collect();
    assert_eq!(lines.len(), 800);
    for line in lines {
        assert!(
            ["microphones", "engine-status", "replacements", "hotkeys"].contains(&line),
            "a mixed journal line: {line:?}"
        );
    }
}

#[test]
fn a_queued_save_outlives_the_page() {
    let fixture = Arc::new(FixtureHome::new(None));
    fixture.set_scene("warnings");
    let page = page(&fixture);
    // The page's job thread waits on a slow read; a save and a Clear queue
    // behind it, and the page closes before they run.
    fixture.hold("dashboard");
    page.refresh();
    wait_for("the read to start", || {
        fixture.calls().iter().filter(|c| *c == "dashboard").count() == 2
    });
    page.fix_cell("live");
    page.clear();
    drop(page);
    assert!(!fixture.state().settings.incremental_transcription_enabled);
    fixture.release();
    wait_for("the save and the Clear", || {
        let s = fixture.state();
        s.settings.incremental_transcription_enabled && s.last.is_none()
    });
}

#[test]
fn a_held_insert_does_not_hold_up_the_page() {
    let fixture = Arc::new(FixtureHome::new(None));
    fixture.set_scene("fallback");
    let page = page(&fixture);
    fixture.hold("paste-last");
    page.paste();
    wait_for("the insert to start", || {
        fixture.calls().contains(&"paste-last".to_string())
    });
    // While Insert waits, a save and a refresh still run.
    page.keep_microphone();
    page.refresh();
    wait_for("the save", || {
        fixture.state().settings.selected_mic_id.as_deref() == Some("default")
    });
    wait_for("the save's answer", || !page.model().saving);
    assert_eq!(page.model().busy, Some(super::model::Busy::Paste));
    fixture.release();
    page.wait_idle();
    let model = page.model();
    assert_eq!(model.busy, None);
    assert_eq!(model.clipboard_label(), "Clipboard restored");
}

/// What Home shows of a scene: the Status card's value, the Model card's
/// detail and the banner's button.
fn first_look(scene: &str) -> (String, String, Option<&'static str>) {
    let fixture = Arc::new(FixtureHome::new(None));
    assert!(fixture.set_scene(scene));
    let model = page(&fixture).model();
    let [status, _, speech, _] = model.cards();
    (
        status.value,
        speech.detail,
        model.banner().map(|b| b.button),
    )
}

#[test]
fn home_says_what_a_dictation_still_needs() {
    let look = |status: &str, detail: &str, button| (status.into(), detail.into(), button);
    assert_eq!(
        first_look("default"),
        look("Ready for dictation", "Whisper", None)
    );
    assert_eq!(
        first_look("first-run"),
        look("Needs a model", "Not downloaded", Some("Get a model"))
    );
    assert_eq!(
        first_look("downloading"),
        look("Getting the model", "Downloading", Some("See progress"))
    );
    assert_eq!(
        first_look("other-model"),
        look("Needs a model", "Not downloaded", Some("Choose a model"))
    );
    assert_eq!(
        first_look("no-microphone"),
        look("No microphone", "Whisper", None)
    );
}

/// The engine's last event of a download that failed: Home reads the models
/// again and stops waiting for it.
#[test]
fn home_stops_waiting_for_a_download_that_failed() {
    use scribe_core::{
        events::CoreEvent, model_manager::ModelDownloadProgress, models::ModelStatus,
    };
    let fixture = Arc::new(FixtureHome::new(None));
    fixture.set_scene("downloading");
    let page = page(&fixture);
    assert_eq!(page.model().cards()[0].value, "Getting the model");
    fixture.edit(|s| s.models.iter_mut().for_each(|m| m.downloading = false));
    page.on_event(&CoreEvent::ModelDownloadProgress(ModelDownloadProgress {
        model_id: "small.en-q5_1".into(),
        bytes_downloaded: 0,
        total_bytes: None,
        percent: None,
        status: ModelStatus::Failed,
    }));
    page.wait_idle();
    assert_eq!(page.model().cards()[0].value, "Needs a model");
    assert_eq!(page.model().banner().unwrap().button, "Get a model");
}

#[test]
fn nothing_is_claimed_missing_before_the_lists_are_read_or_while_dictating() {
    let fixture = Arc::new(FixtureHome::new(None));
    fixture.set_scene("first-run");
    let mut model = page(&fixture).model();
    model.microphones = Some(Vec::new());
    // A dictation that runs says what it does, whatever is missing.
    model.status = Some(AppStatus::Transcribing);
    assert_eq!(model.cards()[0].value, "Transcribing locally");
    // The model comes before the microphone.
    model.status = Some(AppStatus::Idle);
    assert_eq!(model.cards()[0].value, "Needs a model");
    // Neither list read yet.
    model.models = None;
    model.microphones = None;
    assert_eq!(model.cards()[0].value, "Ready for dictation");
    assert_eq!(model.banner(), None);
}

#[test]
fn no_model_chosen_means_the_default_one() {
    use super::model::{Speech, speech};
    let model = |id: &str, downloaded, downloading| super::engine::Model {
        id: id.into(),
        name: id.into(),
        selected: false,
        downloaded,
        downloading,
    };
    let default = scribe_core::models::DEFAULT_MODEL_ID;
    assert_eq!(speech(Some(&[]), None), Speech::Needed);
    assert_eq!(
        speech(Some(&[model(default, true, false)]), None),
        Speech::Ready
    );
    // Another model is here: it has to be chosen.
    let other = [model(default, false, false), model("other", true, false)];
    assert_eq!(speech(Some(&other), None), Speech::Choose);
    // A first model on the way that is not the chosen one.
    let coming = [model(default, false, false), model("other", false, true)];
    assert_eq!(
        speech(Some(&coming), None),
        Speech::Downloading("other".into())
    );
}

#[test]
fn clear_empties_the_card() {
    let fixture = Arc::new(FixtureHome::new(None));
    let page = page(&fixture);
    page.clear();
    page.wait_idle();
    let model = page.model();
    assert!(model.last.is_none());
    assert_eq!(model.last_heading(), "Nothing yet");
    assert!(model.meta().is_empty());
}

#[test]
fn events_move_the_page() {
    use scribe_core::app_state::AppStateSnapshot;
    use scribe_core::events::CoreEvent;
    use scribe_core::incremental::PartialTranscriptEvent;
    let state = |status| {
        CoreEvent::AppState(AppStateSnapshot {
            status,
            error: None,
            updated_at: chrono::Utc::now(),
        })
    };
    let fixture = Arc::new(FixtureHome::new(None));
    let page = page(&fixture);
    fixture.edit(|s| s.status = AppStatus::Recording);
    page.on_event(&state(AppStatus::Recording));
    page.on_event(&CoreEvent::PartialTranscript(PartialTranscriptEvent {
        session_id: "s1".into(),
        text: "Invented words".into(),
        segments: 1,
        finalized: false,
    }));
    page.wait_idle();
    let model = page.model();
    assert!(model.dictating());
    assert_eq!(model.live.as_deref(), Some("Invented words"));
    // Back to Idle: the live words go.
    fixture.edit(|s| s.status = AppStatus::Idle);
    page.on_event(&state(AppStatus::Idle));
    page.wait_idle();
    assert!(page.model().live.is_none());
    assert!(!page.model().dictating());
}

/// The Last transcript card's badge tells where the text went: a Copy moves
/// it, a Copy audio (the recording) does not.
#[test]
fn copy_audio_leaves_the_last_transcripts_badge() {
    use scribe_core::{events::CoreEvent, output::OutputAction};
    let fixture = Arc::new(FixtureHome::new(None));
    let page = page(&fixture);
    let copied = |id: &str, action| {
        let mut result = fixture.copy_last().unwrap();
        result.transcript_id = id.into();
        result.action = action;
        CoreEvent::OutputCompleted(result)
    };
    let last_output = || page.model().last_output.map(|output| output.transcript_id);

    page.on_event(&copied("text", OutputAction::CopyClipboard));
    assert_eq!(last_output().as_deref(), Some("text"));
    page.on_event(&copied("audio", OutputAction::CopyAudio));
    assert_eq!(last_output().as_deref(), Some("text"));
}

#[test]
fn a_burst_of_events_reads_the_dashboard_once_without_a_thread_each() {
    use scribe_core::app_state::AppStateSnapshot;
    use scribe_core::events::CoreEvent;
    let fixture = Arc::new(FixtureHome::new(None));
    let engine: Arc<dyn HomeEngine> = fixture.clone();
    // Far longer than the burst takes, so it lands inside one wait.
    let page = HomeController::with(engine, utc(), Duration::from_secs(1));
    page.start();
    page.wait_idle();
    let reads = || fixture.calls().iter().filter(|c| *c == "dashboard").count();
    let before = reads();
    let idle = CoreEvent::AppState(AppStateSnapshot {
        status: AppStatus::Idle,
        error: None,
        updated_at: chrono::Utc::now(),
    });
    for _ in 0..200 {
        page.on_event(&idle);
    }
    assert_eq!(
        *super::lock(&page.inner.running.0),
        0,
        "no thread waits for each event"
    );
    // Waits out the debounce (no fixed time).
    page.wait_idle();
    assert_eq!(reads(), before + 1, "{:?}", fixture.calls());
}

/// Home left open past midnight: the numbers for today are read again, once,
/// and begin at zero.
#[test]
fn a_new_day_begins_at_zero_on_an_open_page() {
    let fixture = Arc::new(FixtureHome::new(None));
    let page = page(&fixture);
    let reads = || fixture.calls().iter().filter(|c| *c == "dashboard").count();
    let words_today = || page.model().stats()[0].number.clone();
    let before = reads();
    assert_eq!(words_today(), "412");

    // What the engine answers from midnight on.
    fixture.edit(|s| {
        s.stats.words_today = 0;
        s.stats.dictations_today = 0;
    });
    // The date the page read them on, so the test can run at midnight.
    let day = super::lock(&page.inner.day).expect("the page read its numbers");
    page.follow_day(day);
    page.wait_idle();
    assert_eq!(reads(), before, "the same day reads nothing");
    assert_eq!(words_today(), "412");

    page.follow_day(day.succ_opt().expect("a next day"));
    page.wait_idle();
    assert_eq!(reads(), before + 1);
    assert_eq!(words_today(), "0");
    assert_eq!(page.model().stats()[1].number, "0");
}

/// Each look at the date while a read waits (a slow database) asks for no
/// second one.
#[test]
fn a_new_day_is_read_once_while_the_read_waits() {
    let fixture = Arc::new(FixtureHome::new(None));
    let page = page(&fixture);
    let reads = || fixture.calls().iter().filter(|c| *c == "dashboard").count();
    let before = reads();
    let day = super::lock(&page.inner.day).expect("the page read its numbers");
    let next = day.succ_opt().expect("a next day");
    // The page's thread is held in a job asked for before.
    let (release, held) = std::sync::mpsc::channel::<()>();
    page.queue(move |_, _| {
        let _ = held.recv();
    });
    for _ in 0..3 {
        page.follow_day(next);
    }
    drop(release);
    page.wait_idle();
    assert_eq!(reads(), before + 1, "{:?}", fixture.calls());
}

/// The page's thread looks at the date by itself while the page is open, and
/// ends with the page: a closed page or window wakes nothing up.
#[test]
fn the_date_is_watched_only_while_the_page_is_open() {
    let fixture = Arc::new(FixtureHome::new(None));
    let engine: Arc<dyn HomeEngine> = fixture.clone();
    let page = HomeController::with_day_check(
        engine,
        utc(),
        Duration::from_millis(1),
        Duration::from_millis(5),
    );
    page.start();
    page.wait_idle();
    let reads = || fixture.calls().iter().filter(|c| *c == "dashboard").count();
    let before = reads();
    // As if the numbers were read long ago; no event comes.
    let long_ago = chrono::NaiveDate::from_ymd_opt(2026, 1, 1);
    *super::lock(&page.inner.day) = long_ago;
    wait_for("the read of a new day", || reads() > before);
    page.wait_idle();
    assert_ne!(*super::lock(&page.inner.day), long_ago);

    let thread = Arc::downgrade(&page.inner.debouncer);
    drop(page);
    wait_for("the page's thread to end", || thread.strong_count() == 0);
}

#[test]
fn an_action_stays_busy_until_the_read_after_it() {
    let fixture = Arc::new(FixtureHome::new(None));
    let page = page(&fixture);
    let reads = || fixture.calls().iter().filter(|c| *c == "dashboard").count();
    for (busy, act) in [
        (Busy::Paste, HomeController::paste as fn(&HomeController)),
        (Busy::Copy, HomeController::copy),
        (Busy::Clear, HomeController::clear),
    ] {
        let before = reads();
        // The read after the action is held: the action has answered, and
        // the page still says it runs (today's `finally`, after `refresh`).
        fixture.hold("dashboard");
        act(&page);
        wait_for("the read after the action", || reads() == before + 1);
        assert_eq!(page.model().busy, Some(busy));
        fixture.release();
        page.wait_idle();
        assert!(page.model().busy.is_none(), "{busy:?}");
    }
}

#[test]
fn a_clipboard_not_restored_after_insert_says_why() {
    let fixture = Arc::new(FixtureHome::new(None));
    let mut result = fixture.paste_last().expect("the fixture pastes");
    result.clipboard_restore_error = Some("Invented: the clipboard was busy.".into());
    let mut model = HomeModel::new(utc());
    model.output(Ok(result));
    assert_eq!(
        model.error.as_deref(),
        Some("Invented: the clipboard was busy.")
    );
    assert!(model.busy.is_none());
}

#[test]
fn the_replacements_cell_follows_the_file() {
    use scribe_core::events::CoreEvent;
    use scribe_core::replacements_file::ReplacementsInfo;
    use scribe_core::text_replace::TextReplacement;
    let fixture = Arc::new(FixtureHome::new(None));
    let page = page(&fixture);
    let cell = |page: &HomeController| {
        page.model()
            .cells()
            .into_iter()
            .find(|c| c.key == "replacements")
            .map(|c| c.value)
    };
    assert_eq!(cell(&page).as_deref(), Some("0"));
    let row = |from: &str| TextReplacement {
        from: from.into(),
        to: "Invented".into(),
    };
    page.on_event(&CoreEvent::ReplacementsChanged(ReplacementsInfo {
        path: "replacements.txt".into(),
        rows: vec![row("one"), row("two"), row("three")],
        skipped_lines: vec![4],
    }));
    page.wait_idle();
    assert_eq!(
        page.model().replacements.map(|r| (r.rows, r.skipped)),
        Some((3, 1))
    );
    assert_eq!(cell(&page).as_deref(), Some("3"));
}

#[test]
fn a_changed_binding_reads_the_hotkeys_again() {
    use scribe_core::events::CoreEvent;
    let fixture = Arc::new(FixtureHome::new(None));
    let page = page(&fixture);
    let before = fixture.calls().iter().filter(|c| *c == "hotkeys").count();
    let mut settings = fixture.state().settings;
    // The same settings: no new read.
    page.on_event(&CoreEvent::SettingsChanged(settings.clone()));
    page.wait_idle();
    assert_eq!(
        fixture.calls().iter().filter(|c| *c == "hotkeys").count(),
        before
    );
    settings.hotkeys.toggle_dictation = "Ctrl+Alt+T".into();
    page.on_event(&CoreEvent::SettingsChanged(settings));
    page.wait_idle();
    assert_eq!(
        fixture.calls().iter().filter(|c| *c == "hotkeys").count(),
        before + 1
    );
}

#[test]
fn failed_hotkeys_are_listed_and_counted() {
    let mut model = HomeModel::new(utc());
    model.settings = super::fixtures::settings();
    model.hotkeys.note_key = true;
    model.hotkeys.failed = vec![HotkeyAction::ToggleDictation];
    let rows = model.hotkey_rows();
    assert_eq!(rows.len(), 8);
    let toggle = rows.iter().find(|r| r.label == "Toggle dictation").unwrap();
    assert!(toggle.failed);
    assert_eq!(toggle.keys, "~ (tilde)");
    assert_eq!(
        model.hotkey_note(),
        "One hotkey isn't working. Another app may use it."
    );
    // Transform selection goes when Local AI is off.
    model.settings.notes_analysis_enabled = false;
    assert_eq!(model.hotkey_rows().len(), 7);
}

/// "Take a note" says when another program has its keys, and goes when they
/// are the person's own hotkey or the app has no note key.
#[test]
fn take_a_note_is_listed_while_its_keys_are_scribes() {
    let mut model = HomeModel::new(utc());
    model.settings = super::fixtures::settings();
    let note = |m: &HomeModel| {
        let rows = m.hotkey_rows();
        rows.into_iter().find(|r| r.label == "Take a note")
    };
    assert!(note(&model).is_none(), "not before the status is read");
    model.hotkeys.note_key = true;
    let row = note(&model).unwrap();
    assert_eq!(row.keys, "Alt + ~ (tilde)");
    assert!(!row.failed && row.tip.is_empty());

    model.hotkeys.failed = vec![HotkeyAction::NoteDictation];
    let row = note(&model).unwrap();
    assert!(row.failed);
    assert_eq!(
        row.tip,
        "Not registered. Another app may already use this shortcut."
    );
    assert_eq!(
        model.hotkey_note(),
        "One hotkey isn't working. Another app may use it."
    );
    // Where Shift pastes nothing it follows the toggle key itself.
    model.settings.save_audio_clips = false;
    assert_eq!(model.hotkey_rows()[2].label, "Take a note");
}

/// What Home takes from the engine's status of the note key.
#[test]
fn the_note_keys_status_becomes_a_row_and_a_failure() {
    use super::engine::health_of;
    use scribe_core::hotkeys::{HotkeyStatus, NOTE_KEY, NoteKeyStatus};
    let health = |note_key| {
        health_of(&HotkeyStatus {
            bindings: Vec::new(),
            note_chord_active: true,
            note_chord_supported: true,
            hold_release_verification_required: true,
            backend: "native",
            portal_state: None,
            portal_configurable: false,
            control_command: None,
            note_key,
        })
    };
    let key = |registered, used_by| {
        Some(NoteKeyStatus {
            shortcut: NOTE_KEY.into(),
            registered,
            used_by,
            error: None,
        })
    };
    let works = health(key(true, None));
    assert!(works.note_key && works.failed.is_empty());
    let taken = health(key(false, None));
    assert!(taken.note_key);
    assert_eq!(taken.failed, [HotkeyAction::NoteDictation]);
    let own = health(key(false, Some(HotkeyAction::OpenDashboard)));
    assert!(!own.note_key && own.failed.is_empty());
    let none = health(None);
    assert!(!none.note_key && none.failed.is_empty());
}

/// "Paste your voice" follows the key that starts the dictation, and is
/// listed only while Shift pastes the recording.
#[test]
fn paste_your_voice_is_listed_while_it_works() {
    use scribe_core::settings::OutputMode;
    let mut model = HomeModel::new(utc());
    model.settings = super::fixtures::settings();
    model.hotkeys.note_key = true;
    let listed = |m: &HomeModel| {
        m.hotkey_rows()
            .iter()
            .any(|r| r.label == "Paste your voice")
    };
    let rows = model.hotkey_rows();
    let labels: Vec<_> = rows.iter().map(|r| r.label).collect();
    assert_eq!(
        labels,
        [
            "Hold to talk",
            "Toggle dictation",
            "Paste your voice",
            "Take a note",
            "Paste last transcript",
            "Open Scribe",
            "Discard recording",
            "Transform selection"
        ]
    );
    assert_eq!(rows[2].keys, "Shift as you talk");
    assert!(!rows[2].failed && rows[2].tip.is_empty());

    model.settings.save_audio_clips = false;
    assert!(!listed(&model), "no recording is kept");
    model.settings.save_audio_clips = true;
    for (mode, works) in [
        (OutputMode::CopyClipboard, false),
        (OutputMode::SaveOnly, false),
        (OutputMode::CopyAndPaste, true),
        (OutputMode::AutoPaste, true),
    ] {
        model.settings.output_mode = mode.clone();
        assert_eq!(listed(&model), works, "{mode:?}");
    }
}

#[test]
fn a_copy_without_global_hotkeys_says_so_and_blames_no_other_app() {
    let mut model = HomeModel::new(utc());
    model.settings = super::fixtures::settings();
    // What the engine reads in such a copy: every binding unregistered.
    model.hotkeys.failed = super::model::HOTKEY_ORDER.to_vec();
    model.hotkeys.failed.push(HotkeyAction::NoteDictation);
    model.hotkeys.note_key = true;
    model.hotkeys.off = true;
    let rows = model.hotkey_rows();
    assert_eq!(rows.len(), 8, "{rows:?}");
    assert!(
        rows.iter().all(|r| !r.failed && r.tip.is_empty()),
        "{rows:?}"
    );
    assert_eq!(
        model.hotkey_note(),
        "Started without --hotkeys: this copy takes no hotkeys."
    );
    assert!(!model.hotkey_note_warns());
    // A real failure in a copy that takes them keeps today's words.
    model.hotkeys.off = false;
    model.hotkeys.failed = vec![HotkeyAction::ToggleDictation, HotkeyAction::OpenDashboard];
    assert_eq!(
        model.hotkey_note(),
        "2 hotkeys aren't working. Another app may use them."
    );
    assert!(model.hotkey_note_warns());
}
