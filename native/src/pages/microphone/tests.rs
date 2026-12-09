use std::sync::Arc;
use std::time::Duration;

use scribe_core::{
    app_state::{AppStateSnapshot, AppStatus},
    audio::{AudioLevelEvent, RecordingErrorEvent},
    error::CommandError,
    events::CoreEvent,
    settings::AppSettings,
};

use super::MicrophoneController;
use super::engine::{Change, Field, Mic, MicSettings, MicrophoneEngine, Switch};
use super::fixtures::{self, FixtureMicrophone, LIST_FAILURE};
use super::model::{
    Badge, MicrophoneModel, Resolved, bounds, clean_mic_name, error_text, field_blocked,
    readable_ms, resolve,
};

fn mic(id: &str, name: &str, default: bool) -> Mic {
    Mic {
        id: id.into(),
        name: name.into(),
        is_default: default,
        is_available: true,
    }
}

fn page() -> (Arc<FixtureMicrophone>, MicrophoneController) {
    let engine = Arc::new(FixtureMicrophone::new(None));
    engine.set_record_ms(5);
    let player = engine.player();
    let page = MicrophoneController::new(engine.clone(), player);
    page.start();
    page.wait_idle();
    (engine, page)
}

/// Waits for what another thread (the clip player's end) changes.
fn eventually(what: &str, done: impl Fn() -> bool) {
    for _ in 0..300 {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{what} never happened");
}

#[test]
fn every_setting_names_a_stored_setting() {
    // The engine rejects a key that is not a setting, so each must merge.
    let mut changes: Vec<Change> = Switch::ALL
        .iter()
        .map(|s| Change::Switch(*s, false))
        .collect();
    changes.extend(Field::ALL.iter().map(|f| Change::Ms(*f, 123_456)));
    changes.push(Change::Mic(Some("usb".into())));
    for change in changes {
        let merged =
            scribe_core::settings_store::merge_patch(&AppSettings::default(), &change.patch())
                .unwrap_or_else(|e| panic!("{}: {}", change.key(), e.message));
        let mut expected = MicSettings::default();
        expected.apply(&change);
        assert_eq!(MicSettings::from_settings(&merged), expected, "{change:?}");
    }
    let merged = scribe_core::settings_store::merge_patch(
        &AppSettings {
            selected_mic_id: Some("usb".into()),
            ..AppSettings::default()
        },
        &Change::Mic(None).patch(),
    )
    .unwrap();
    assert_eq!(merged.selected_mic_id, None, "the default device is null");
}

#[test]
fn a_windows_capture_name_shows_its_inner_name() {
    assert_eq!(
        clean_mic_name("Microphone (Realtek(R) Audio)"),
        "Realtek(R) Audio"
    );
    assert_eq!(clean_mic_name("  microphone(FIFINE)  "), "FIFINE");
    assert_eq!(
        clean_mic_name("Headset Microphone (HyperX Cloud II)"),
        "Headset Microphone (HyperX Cloud II)"
    );
    assert_eq!(clean_mic_name("Microphone ()"), "Microphone ()");
    assert_eq!(clean_mic_name("Microphone"), "Microphone");
}

#[test]
fn the_device_used_is_the_saved_one_else_the_default_else_the_first() {
    let list = vec![
        mic("a", "First", false),
        mic("b", "Default one", true),
        mic("c", "Headset", false),
    ];
    assert_eq!(resolve(None, None), Resolved::Loading);
    assert_eq!(resolve(Some(&[]), None), Resolved::None);
    assert_eq!(resolve(Some(&[]), Some("c")), Resolved::None);
    let used = |selected: Option<&str>| match resolve(Some(&list), selected) {
        Resolved::Device { mic, fell_back } => (mic.id, fell_back),
        other => panic!("{other:?}"),
    };
    assert_eq!(used(None), ("b".into(), false));
    assert_eq!(used(Some("c")), ("c".into(), false));
    // Found by name too (`microphone.name === selectedMicId`).
    assert_eq!(used(Some("Headset")), ("c".into(), false));
    assert_eq!(used(Some("gone")), ("b".into(), true));
    let no_default = vec![mic("a", "First", false)];
    assert!(matches!(
        resolve(Some(&no_default), Some("gone")),
        Resolved::Device { mic, fell_back: true } if mic.id == "a"
    ));
}

#[test]
fn what_the_input_card_says() {
    let mut model = MicrophoneModel::default();
    // Opening: scanning, nothing known yet.
    assert_eq!(model.badge(), Badge::Scanning);
    assert_eq!(model.shown_name(), "-");
    assert_eq!(model.options(), vec!["Default input device".to_string()]);
    assert!(!model.can_record());

    model.mics = fixtures::devices();
    model.mics_loading = false;
    assert_eq!(model.badge(), Badge::Ready);
    assert_eq!(
        model.shown_name(),
        "Default input device (Realtek(R) Audio)"
    );
    assert_eq!(
        model.options(),
        vec![
            "Default input device (Realtek(R) Audio)".to_string(),
            "Microphone (Realtek(R) Audio) (default)".to_string(),
            "Headset Microphone (HyperX Cloud II)".to_string(),
        ]
    );
    assert_eq!(model.current(), 0);
    assert_eq!(model.fallback(), None);
    assert!(model.can_record());

    model.settings.selected_mic_id = Some("usb".into());
    assert_eq!(model.shown_name(), "Headset Microphone (HyperX Cloud II)");
    assert_eq!(model.current(), 2);

    // A saved device that is not connected: the default, said so.
    model.settings.selected_mic_id = Some("gone".into());
    assert_eq!(model.shown_name(), "Realtek(R) Audio");
    assert_eq!(model.current(), 0);
    assert_eq!(
        model.fallback().as_deref(),
        Some(
            "Your saved microphone isn't connected, so Scribe records with the default microphone instead."
        )
    );

    // A device whose name says "default" gets no tag.
    model.mics = vec![mic("x", "Default Mic", true)];
    assert_eq!(model.options()[1], "Default Mic");

    model.mics.clear();
    model.settings.selected_mic_id = None;
    assert_eq!(model.shown_name(), "No microphone found");

    model.mics_error = Some(LIST_FAILURE.into());
    assert_eq!(model.badge(), Badge::NeedsAttention);
    assert_eq!(model.shown_name(), "-");
    assert!(!model.can_record());
}

#[test]
fn the_meter_and_the_waveform_follow_the_level_and_rest_after() {
    let mut model = MicrophoneModel::default();
    assert_eq!(model.meter(), 0.04, "at least 4%");
    assert!(model.bars.settled());
    model.set_level(0.62, 0.05);
    assert_eq!(model.level, 62);
    assert!((model.meter() - 0.62).abs() < 1e-6);
    let mut scales = model.bars.tick();
    assert!(!model.bars.settled(), "the bars rise over several frames");
    for _ in 0..10 {
        scales = model.bars.tick();
    }
    // The newest level enters on the right, tapered by the envelope.
    assert!(scales[14] > 0.14, "{scales:?}");
    model.rest();
    assert!(
        !model.bars.settled(),
        "the bars ease back over several frames"
    );
    assert_eq!(model.level, 0);
    for _ in 0..200 {
        model.bars.tick();
    }
    assert!(model.bars.settled());
}

#[test]
fn milliseconds_read_as_today_writes_them() {
    assert_eq!(readable_ms(0.0), "0 s");
    assert_eq!(readable_ms(1600.0), "1.6 s");
    assert_eq!(readable_ms(3000.0), "3 s");
    assert_eq!(readable_ms(25_000.0), "25 s");
    assert_eq!(readable_ms(60_000.0), "1 min");
    assert_eq!(readable_ms(90_000.0), "1 min 30 s");
    assert_eq!(readable_ms(600_000.0), "10 min");
    assert_eq!(readable_ms(1_800_000.0), "30 min");
}

#[test]
fn a_field_takes_digits_and_saves_within_its_bounds() {
    let mut model = MicrophoneModel::default();
    let i = Field::SplitPause.index();
    assert_eq!(model.edit(Field::SplitPause, "12a3x"), "123");
    // Below its 200 ms: 200 is saved.
    let save = model.commit(Field::SplitPause).expect("a save");
    assert_eq!(save.change, Change::Ms(Field::SplitPause, 200));
    assert_eq!(model.drafts[i], "200");
    model.saved(&save, Ok(model.settings.clone()));
    // Above its 10000 ms.
    model.edit(Field::SplitPause, "99999");
    let save = model.commit(Field::SplitPause).unwrap();
    assert_eq!(save.change, Change::Ms(Field::SplitPause, 10_000));
    model.saved(&save, Ok(model.settings.clone()));
    // An empty field shows the stored value again and saves nothing.
    model.edit(Field::SplitPause, "");
    assert!(model.commit(Field::SplitPause).is_none());
    assert_eq!(model.drafts[i], "10000");
    // The same value saves nothing.
    assert!(model.commit(Field::SplitPause).is_none());
    // "Silence stops any recording after" may not go under the shortest
    // recording.
    assert_eq!(
        bounds(Field::AnyStop, &model.settings).0,
        model.settings.shortest_ms
    );
    model.edit(Field::AnyStop, "5");
    let save = model.commit(Field::AnyStop).unwrap();
    assert_eq!(
        save.change,
        Change::Ms(Field::AnyStop, model.settings.shortest_ms)
    );
}

#[test]
fn a_refused_save_puts_the_setting_back_and_says_why() {
    let mut model = MicrophoneModel::default();
    let save = model.change(Change::Switch(Switch::Live, false)).unwrap();
    assert!(!model.settings.live);
    assert!(model.saving);
    // Nothing else is saved while one runs.
    assert!(
        model
            .change(Change::Switch(Switch::SilenceTrim, false))
            .is_none()
    );
    model.saved(
        &save,
        Err(CommandError::new("fixture_failure", "Could not save.")),
    );
    assert!(model.settings.live);
    assert_eq!(model.error.as_deref(), Some("Could not save."));
    // The next save clears the line.
    model
        .change(Change::Switch(Switch::SilenceTrim, false))
        .unwrap();
    assert!(model.error.is_none());
}

#[test]
fn what_turns_a_setting_off() {
    let mut s = MicSettings::default();
    assert!(Field::ALL.iter().all(|f| field_blocked(*f, &s).is_none()));
    s.auto_stop = false;
    assert_eq!(
        field_blocked(Field::AutoStopPause, &s),
        Some("Off because Auto-stop on silence is off.")
    );
    assert!(field_blocked(Field::AnyStop, &s).is_some());
    s.split_on_pause = false;
    assert_eq!(
        field_blocked(Field::SplitPause, &s),
        Some("Off because Split on pause is off.")
    );
    s.live = false;
    assert_eq!(
        field_blocked(Field::SplitPause, &s),
        Some("Off because Live transcription is off.")
    );
    assert!(field_blocked(Field::LongestPhrase, &s).is_some());
    assert!(field_blocked(Field::Shortest, &s).is_none());
    assert!(field_blocked(Field::HardStop, &s).is_none());
}

#[test]
fn errors_read_as_today_shows_them() {
    assert_eq!(
        error_text(&CommandError::new("microphone_unavailable", "raw")),
        "The selected microphone is unavailable. Reconnect it or choose another input device."
    );
    assert_eq!(
        error_text(&CommandError::new("other", "As said.")),
        "As said."
    );
    assert_eq!(error_text(&CommandError::new("bare_code", "")), "bare_code");
    // Every code the shell's one table maps reads as there.
    for (code, text) in crate::friendly_error::FRIENDLY {
        assert_eq!(error_text(&CommandError::new(code, "raw")), text, "{code}");
    }
}

#[test]
fn the_controller_lists_saves_and_reads_the_devices_again() {
    let (engine, page) = page();
    let model = page.model();
    assert_eq!(model.badge(), Badge::Ready);
    assert_eq!(model.mics, fixtures::devices());
    assert!(engine.calls().contains(&"settings".to_string()));

    // Choosing the headset saves it and reads the devices again.
    let reads = |e: &FixtureMicrophone| e.calls().iter().filter(|c| *c == "microphones").count();
    let before = reads(&engine);
    assert_eq!(page.model().option_ids(), ["", "default", "usb"]);
    page.choose("usb");
    page.wait_idle();
    page.wait_idle();
    assert_eq!(engine.stored().selected_mic_id.as_deref(), Some("usb"));
    assert!(
        engine
            .calls()
            .contains(&"set selectedMicId=usb".to_string())
    );
    assert_eq!(reads(&engine), before + 1);
    assert_eq!(page.model().current(), 2);
    page.choose("");
    page.wait_idle();
    assert!(
        engine
            .calls()
            .contains(&"set selectedMicId=null".to_string())
    );

    // A switch and a field.
    page.set(Change::Switch(Switch::SilenceTrim, false));
    page.wait_idle();
    assert!(!engine.stored().silence_trim);
    page.edit(Field::HardStop, "120000");
    page.commit(Field::HardStop);
    page.wait_idle();
    assert_eq!(engine.stored().hard_stop_ms, 120_000);

    // The list fails: the badge and the error line, Refresh reads again.
    engine.set_scene("failing");
    page.load_microphones();
    page.wait_idle();
    assert_eq!(page.model().badge(), Badge::NeedsAttention);
    assert_eq!(page.model().mics_error.as_deref(), Some(LIST_FAILURE));
    engine.set_scene("ready");
    page.load_microphones();
    page.wait_idle();
    assert_eq!(page.model().badge(), Badge::Ready);
}

#[test]
fn record_test_then_play_test() {
    let (engine, page) = page();
    assert!(!page.model().can_play(), "nothing to play before a test");
    engine.hold();
    page.record();
    assert!(page.model().testing);
    assert!(!page.model().can_record());
    assert!(!page.model().can_play());
    engine.release();
    page.wait_idle();
    let model = page.model();
    assert!(!model.testing);
    assert!(model.has_clip);
    assert!(model.can_play());
    assert!(engine.calls().contains(&"record 1600".to_string()));

    engine.player().set_hold(true);
    page.play();
    page.wait_idle();
    assert!(page.model().playing);
    assert!(engine.player().calls().contains(&"play 1.6".to_string()));
    engine.player().set_hold(false);

    // A new page starts without a clip, as today's; the clip ends.
    let (engine, page) = self::page();
    page.record();
    page.wait_idle();
    page.play();
    page.wait_idle();
    eventually("the clip's end", || !page.model().playing);
    assert!(page.model().clip_error.is_none());
    let _ = engine;
}

#[test]
fn a_failed_test_says_why_unless_the_engine_already_did() {
    let (engine, page) = page();
    engine.fail_record("microphone_muted", "Your microphone is muted in Windows.");
    page.record();
    page.wait_idle();
    assert!(page.model().mics_error.is_none(), "announced by the engine");
    assert!(!page.model().has_clip);
    engine.fail_record("recording_failed", "raw");
    page.record();
    page.wait_idle();
    assert_eq!(
        page.model().mics_error.as_deref(),
        Some("Recording failed. Check the selected microphone, then try again.")
    );
    assert!(!page.model().can_record(), "Record test waits for Refresh");
}

#[test]
fn saves_queued_when_the_page_closes_are_still_made() {
    let engine = Arc::new(FixtureMicrophone::new(None));
    let page = MicrophoneController::new(engine.clone(), engine.player());
    // A slow read first, so the save is still queued when the page closes.
    engine.set_read_ms(300);
    page.start();
    page.set(Change::Switch(Switch::SilenceTrim, false));
    // The page shows it at once, then closes before the engine answers.
    assert!(!page.model().settings.silence_trim);
    drop(page);
    eventually("the queued save", || !engine.stored().silence_trim);
    assert!(
        engine
            .calls()
            .contains(&"set silenceTrimEnabled=false".to_string())
    );
}

#[test]
fn a_hung_device_list_does_not_hold_up_a_save() {
    let (engine, page) = page();
    engine.hold_list();
    // Choosing a device reads the list again; that read hangs.
    page.choose("usb");
    eventually("the device save", || {
        engine.stored().selected_mic_id.as_deref() == Some("usb")
    });
    eventually("the list read", || {
        engine
            .calls()
            .iter()
            .filter(|c| *c == "microphones")
            .count()
            >= 2
    });
    assert!(page.model().mics_loading, "the list read still hangs");
    // A switch saves while the list still hangs.
    page.set(Change::Switch(Switch::SilenceTrim, false));
    eventually("the switch save", || !engine.stored().silence_trim);
    assert!(!page.model().saving);
    engine.release_list();
    page.wait_idle();
    assert!(!page.model().mics_loading);
}

#[test]
fn the_waveform_comes_to_rest_after_a_test_clip() {
    // A test clip's levels arrive, then stop, with no dictation state
    // change: the frames still end, the bars held at the last levels.
    let mut model = MicrophoneModel::default();
    for _ in 0..40 {
        model.set_level(0.5, 0.05);
    }
    let mut frames = 0;
    while !model.bars.settled() {
        model.bars.tick();
        frames += 1;
        assert!(frames < 600, "the bars never came to rest");
    }
    assert!(model.bars.scales()[14] > 0.2, "held at the last levels");
}

#[test]
fn a_closed_page_draws_nothing() {
    let (engine, page) = page();
    let drawn = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = drawn.clone();
    page.on_change(move || {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    engine.hold();
    page.record();
    let before = drawn.load(std::sync::atomic::Ordering::SeqCst);
    page.detach();
    engine.release();
    page.wait_idle();
    assert!(page.model().has_clip, "the test still ended");
    assert_eq!(
        drawn.load(std::sync::atomic::Ordering::SeqCst),
        before,
        "nothing drawn after the page closed"
    );
}

#[test]
fn a_level_changes_only_the_meter() {
    let (_engine, page) = page();
    let drawn = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let leveled = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (d, l) = (drawn.clone(), leveled.clone());
    page.on_change(move || {
        d.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    page.on_level(move || {
        l.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    for _ in 0..25 {
        page.on_event(&CoreEvent::AudioLevel(AudioLevelEvent {
            session_id: "s".into(),
            level: 0.5,
            peak: 0.6,
            rms: 0.04,
        }));
    }
    assert_eq!(drawn.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(leveled.load(std::sync::atomic::Ordering::SeqCst), 25);
    assert_eq!(page.meter(), 0.5);
}

#[test]
fn a_test_clip_does_not_hold_up_a_save() {
    let (engine, page) = page();
    engine.hold();
    page.record();
    page.set(Change::Switch(Switch::Live, false));
    eventually("the save during the test", || !engine.stored().live);
    assert!(page.model().testing, "the test still records");
    engine.release();
    page.wait_idle();
    assert!(!page.model().testing);
    assert!(page.model().has_clip);
}

#[test]
fn the_engine_events_reach_the_page() {
    let (_engine, page) = page();
    page.on_event(&CoreEvent::AudioLevel(AudioLevelEvent {
        session_id: "s".into(),
        level: 0.5,
        peak: 0.6,
        rms: 0.04,
    }));
    assert_eq!(page.model().level, 50);
    page.on_event(&CoreEvent::AppState(AppStateSnapshot {
        status: AppStatus::Recording,
        error: None,
        updated_at: chrono::Utc::now(),
    }));
    assert_eq!(page.model().level, 50, "still recording");
    page.on_event(&CoreEvent::AppState(AppStateSnapshot {
        status: AppStatus::Transcribing,
        error: None,
        updated_at: chrono::Utc::now(),
    }));
    assert_eq!(page.model().level, 0);
    page.on_event(&CoreEvent::RecordingError(RecordingErrorEvent {
        code: "microphone_lost".into(),
        message: "Your microphone stopped sending audio.".into(),
    }));
    assert_eq!(
        page.model().mics_error.as_deref(),
        Some("Your microphone stopped sending audio.")
    );
    let settings = AppSettings {
        silence_trim_enabled: false,
        ..AppSettings::default()
    };
    page.on_event(&CoreEvent::SettingsChanged(settings));
    assert!(!page.model().settings.silence_trim);
}

#[test]
fn a_row_clicked_after_the_devices_changed_saves_the_device_it_showed() {
    let (engine, page) = page();
    // The list as drawn: the default, the Realtek device, the headset; the
    // drop-down keeps each row's id.
    let drawn = page.model().option_ids()[2].clone();
    // The devices are read again in another order before the click lands
    // on the third row: the headset's row as drawn, the Realtek device's
    // place now.
    let mut swapped = fixtures::devices();
    swapped.reverse();
    engine.set_devices(swapped);
    page.load_microphones();
    page.wait_idle();
    assert_eq!(page.model().option_ids()[2], "default");
    page.choose(&drawn);
    page.wait_idle();
    assert_eq!(engine.stored().selected_mic_id.as_deref(), Some("usb"));
}

/// An engine whose every call panics once (`armed`), then answers as the
/// fixture does.
struct Panicky {
    fixture: FixtureMicrophone,
    armed: std::sync::atomic::AtomicBool,
}

impl Panicky {
    fn trip(&self) {
        if self.armed.swap(false, std::sync::atomic::Ordering::SeqCst) {
            panic!("an engine call panicked (on purpose)");
        }
    }
    fn arm(&self) {
        self.armed.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

impl MicrophoneEngine for Panicky {
    fn settings(&self) -> Result<MicSettings, CommandError> {
        self.trip();
        self.fixture.settings()
    }
    fn save(&self, change: &Change) -> Result<MicSettings, CommandError> {
        self.trip();
        self.fixture.save(change)
    }
    fn microphones(&self) -> Result<Vec<Mic>, CommandError> {
        self.trip();
        self.fixture.microphones()
    }
    fn record_test(&self, ms: u64) -> Result<(), CommandError> {
        self.trip();
        self.fixture.record_test(ms)
    }
    fn test_clip(&self) -> Result<Vec<u8>, CommandError> {
        self.trip();
        self.fixture.test_clip()
    }
}

#[test]
fn a_panic_in_the_engine_leaves_the_page_usable() {
    let fixture = FixtureMicrophone::new(None);
    fixture.set_record_ms(5);
    let player = fixture.player();
    let engine = Arc::new(Panicky {
        fixture,
        armed: Default::default(),
    });
    let page = MicrophoneController::new(engine.clone(), player);
    page.start();
    page.wait_idle();

    // A save that panics: the switch goes back with an error line, the
    // page is not left saving, and the next save is made.
    engine.arm();
    page.set(Change::Switch(Switch::SilenceTrim, false));
    page.wait_idle();
    let model = page.model();
    assert!(!model.saving, "not left saving");
    assert!(model.settings.silence_trim, "the switch went back");
    assert!(model.error.is_some(), "the error line says so");
    page.set(Change::Switch(Switch::Live, false));
    page.wait_idle();
    assert!(!engine.settings().unwrap().live, "the next save was made");

    // A test clip that panics: Record test comes back.
    engine.arm();
    page.record();
    page.wait_idle();
    assert!(!page.model().testing, "not left testing");

    // A device read that panics: the list says so and lists again.
    engine.arm();
    page.load_microphones();
    page.wait_idle();
    assert!(!page.model().mics_loading, "not left scanning");
    page.load_microphones();
    page.wait_idle();
    assert_eq!(page.model().mics, fixtures::devices());

    // A play that panics: Play test comes back.
    page.record();
    page.wait_idle();
    assert!(page.model().can_play(), "a clip to play");
    engine.arm();
    page.play();
    page.wait_idle();
    assert!(page.model().clip_error.is_some(), "the line says so");
    assert!(!page.model().playing, "not left playing");
}

#[test]
fn calls_heard_at_once_on_two_threads_keep_a_line_each() {
    // The device list and a save are heard on two threads; the proof reads
    // the journal line by line (a run had "settingsmicrophones").
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("microphone-calls.txt");
    let threads: Vec<_> = ["microphones", "set selectedMicId=usb"]
        .into_iter()
        .map(|call| {
            let path = path.clone();
            std::thread::spawn(move || {
                for _ in 0..500 {
                    fixtures::write_journal(Some(&path), call);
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
        lines
            .iter()
            .all(|line| *line == "microphones" || *line == "set selectedMicId=usb"),
        "a line ran into another"
    );
}

/// Every line logged by the page's own threads (named `microphone…`), for
/// the test below; installed once for the whole test binary.
fn page_log() -> &'static std::sync::Mutex<Vec<String>> {
    struct Keep(&'static std::sync::Mutex<Vec<String>>);
    impl log::Log for Keep {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }
        fn log(&self, record: &log::Record) {
            let on_page = std::thread::current()
                .name()
                .is_some_and(|n| n.starts_with("microphone"));
            if on_page {
                self.0.lock().unwrap().push(record.args().to_string());
            }
        }
        fn flush(&self) {}
    }
    static LINES: std::sync::OnceLock<&'static std::sync::Mutex<Vec<String>>> =
        std::sync::OnceLock::new();
    LINES.get_or_init(|| {
        let lines: &'static std::sync::Mutex<Vec<String>> =
            Box::leak(Box::new(std::sync::Mutex::new(Vec::new())));
        if log::set_boxed_logger(Box::new(Keep(lines))).is_ok() {
            log::set_max_level(log::LevelFilter::Trace);
        }
        lines
    })
}

/// A player that refuses every clip with words that name a device.
struct Refusing;

const DEVICE_WORDS: &str = "Speakers (Private Brand X200) is busy";

impl crate::pages::history::player::ClipPlayer for Refusing {
    fn play(&self, _wav: Vec<u8>, _finished: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        Err(DEVICE_WORDS.into())
    }
    fn stop(&self) {}
}

#[test]
fn a_clip_the_player_refuses_is_logged_by_code_only() {
    let log = page_log();
    let engine = Arc::new(FixtureMicrophone::new(None));
    engine.set_record_ms(5);
    let page = MicrophoneController::new(engine, Arc::new(Refusing));
    page.start();
    // Record test waits for the opening device read.
    page.wait_idle();
    page.record();
    page.wait_idle();
    page.play();
    page.wait_idle();
    // The page shows the player's words, as today's shows the error.
    assert_eq!(page.model().clip_error.as_deref(), Some(DEVICE_WORDS));
    let lines = log.lock().unwrap().clone();
    assert!(
        lines.iter().any(|l| l.contains("did not play")),
        "the refusal is logged: {lines:?}"
    );
    assert!(
        lines.iter().all(|l| !l.contains("Private Brand")),
        "a logged line names the device: {lines:?}"
    );
}
