//! The Home page in the main window on Slint's headless platform, on the
//! fixture engine: every card, cell, stat and hotkey is named in the
//! accessibility tree; the cards and cells open their pages through the
//! window's navigation, by mouse and by keyboard (Tab, Shift+Tab, Space,
//! Enter); Insert, Copy and Clear reach the engine; a setup fix saves, a
//! refused one goes back and shows the error line with Refresh; "Make this my
//! microphone" saves the microphone in use; the engine's events (through the
//! shell's state) bring in a dictation's live words and take them away; and
//! the page's state goes when the page closes. One test, so the testing
//! backend is set up once.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleLiveness, AccessibleRole, ElementHandle};
use scribe_core::{
    app_state::{AppStateSnapshot, AppStatus},
    events::CoreEvent,
    incremental::PartialTranscriptEvent,
    replacements_file::ReplacementsInfo,
    settings::GpuAcceleration,
    text_replace::TextReplacement,
};
use scribe_native::{
    nav::Page,
    pages::home::fixtures::{FixtureHome, LAST_TEXT},
    state::ShellState,
    window::MainWindow,
};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
type Ui = scribe_native::ui::ScribeWindow;

/// Lets the page's threads finish, then runs what they queued for the
/// interface thread (and a deferred navigation), as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..4 {
        if let Some(page) = main.home() {
            page.wait_idle();
        }
        slint::invoke_from_event_loop(|| {
            let _ = slint::quit_event_loop();
        })
        .unwrap();
        slint::run_event_loop().unwrap();
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
        slint::platform::update_timers_and_animations();
    }
    // What the last tick's timers started (a deferred navigation's page)
    // runs and is drawn before the test goes on.
    if let Some(page) = main.home() {
        page.wait_idle();
    }
    drain();
}

/// Runs what is queued for the interface thread, without waiting for the
/// page's threads (one of them is held).
fn drain() {
    slint::invoke_from_event_loop(|| {
        let _ = slint::quit_event_loop();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
}

fn with_role(ui: &Ui, label: &str, role: AccessibleRole) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label).find(|e| e.accessible_role() == Some(role))
}

fn button(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Button).unwrap_or_else(|| panic!("the {label} button"))
}

fn says(ui: &Ui, text: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, text)
        .any(|e| e.accessible_role() == Some(AccessibleRole::Text))
}

/// How a screen reader is told when the element named `label` appears or
/// changes.
fn live(ui: &Ui, label: &str, role: AccessibleRole) -> Option<AccessibleLiveness> {
    with_role(ui, label, role)
        .unwrap_or_else(|| panic!("{label}"))
        .accessible_live_region()
}

fn click(e: &ElementHandle) {
    e.mock_single_click(PointerEventButton::Left);
}

fn press(ui: &Ui, text: impl Into<slint::SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

fn shift_tab(ui: &Ui) {
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    press(ui, Key::Tab);
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
}

fn count(fixture: &FixtureHome, call: &str) -> usize {
    fixture.calls().iter().filter(|c| *c == call).count()
}

fn status(status: AppStatus) -> CoreEvent {
    CoreEvent::AppState(AppStateSnapshot {
        status,
        error: None,
        updated_at: chrono::Utc::now(),
    })
}

/// Back to a fresh Home page.
fn home(main: &MainWindow) {
    main.navigate(Page::Home);
    pump(main);
    assert!(main.home().is_some());
}

#[test]
fn the_home_page_works_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let state = Arc::new(ShellState::new());
    let main = MainWindow::new(true, state.clone(), None);
    let fixture = Arc::new(FixtureHome::new(None));
    main.use_home(fixture.clone());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    pump(&main);
    assert_eq!(ui.get_page_title(), "Home");
    assert!(main.home().is_some(), "Home is the first page");
    for call in [
        "dashboard",
        "models",
        "microphones",
        "engine-status",
        "hotkeys",
        "replacements",
    ] {
        assert_eq!(count(&fixture, call), 1, "{call}: {:?}", fixture.calls());
    }
    assert_eq!(count(&fixture, "gpu"), 0, "no GPU probe while it is on");

    // ---- what it shows, by name ----
    let card = button(&ui, "Status: Ready for dictation");
    assert_eq!(
        card.accessible_description().as_deref(),
        Some("Open Dictation settings")
    );
    button(&ui, "Microphone: Realtek(R) Audio");
    let model = button(&ui, "Model: Small English Q5_1");
    assert_eq!(
        model.accessible_description().as_deref(),
        Some("Open Models and language. Whisper")
    );
    assert_eq!(
        live(&ui, "Whisper", AccessibleRole::Text),
        Some(AccessibleLiveness::Polite),
        "a card's detail is a status"
    );
    button(&ui, "After dictation: Insert at cursor");
    button(&ui, "GPU: On");
    button(&ui, "Custom words: 56 / 450");
    button(&ui, "Replacements: 0");
    button(&ui, "Model kept loaded: Off");
    button(&ui, "Live transcription: On");
    for stat in [
        "Words today: 412",
        "Dictations today: 9",
        "Speaking speed: 148 wpm",
        "Transcribe time: 412 ms",
        "Recording time: 11.8 s",
        "Total words: 48,213",
    ] {
        assert!(says(&ui, stat), "{stat}");
    }
    assert!(with_role(&ui, "Last transcript", AccessibleRole::Groupbox).is_some());
    assert!(says(&ui, LAST_TEXT));
    assert!(says(&ui, "38 words"));
    for row in [
        "Hold to talk: Ctrl + Win",
        "Toggle dictation: ~ (tilde)",
        "In Toggle dictation, while you talk: Q saves a note, A pastes the audio. Press again for text.",
        "Paste last transcript: Ctrl + Alt + V",
        "Open Scribe: Ctrl + Alt + F",
        "Discard recording: Ctrl + Alt + X",
        "Transform selection: Ctrl + Alt + R",
    ] {
        assert!(says(&ui, row), "{row}");
    }
    assert!(with_role(&ui, "Get a model", AccessibleRole::Button).is_none());
    assert!(with_role(&ui, "Refresh", AccessibleRole::Button).is_none());

    // ---- the last six months: the map says its days, a day and a week at a
    // time, and "All stats" opens the page ----
    assert!(with_role(&ui, "Your last 6 months", AccessibleRole::Groupbox).is_some());
    assert!(says(&ui, "6-day streak"));
    let cells = main
        .home()
        .unwrap()
        .model()
        .half_year
        .unwrap()
        .map
        .cells
        .clone();
    let day = |back: usize| cells[cells.len() - 1 - back].text.clone();
    let stands_on = |ui: &Ui| {
        with_role(ui, "Words by day", AccessibleRole::Slider)
            .expect("the map")
            .accessible_value()
            .unwrap_or_default()
            .to_string()
    };
    assert_eq!(stands_on(&ui), day(0), "today first");
    let map = with_role(&ui, "Words by day", AccessibleRole::Slider).unwrap();
    map.invoke_accessible_decrement_action();
    assert_eq!(stands_on(&ui), day(1));
    map.invoke_accessible_increment_action();
    map.invoke_accessible_increment_action();
    assert_eq!(stands_on(&ui), day(0), "no day after today");
    button(&ui, "All stats").invoke_accessible_default_action();
    pump(&main);
    assert_eq!(ui.get_page_title(), "Stats");
    home(&main);

    // ---- a page that was closed never draws over the one that replaced
    // it (kept alive here, as a held Insert or a queued save keeps it) ----
    let closed = main.home().unwrap();
    main.navigate(Page::About);
    pump(&main);
    home(&main);
    closed.on_event(&CoreEvent::ReplacementsChanged(ReplacementsInfo {
        path: "replacements.txt".into(),
        rows: vec![TextReplacement {
            from: "invented".into(),
            to: "Invented".into(),
        }],
        skipped_lines: vec![],
    }));
    pump(&main);
    assert_eq!(closed.model().replacements.map(|r| r.rows), Some(1));
    button(&ui, "Replacements: 0");
    assert!(with_role(&ui, "Replacements: 1", AccessibleRole::Button).is_none());
    drop(closed);

    // ---- a card opens its page, after the click; Home's state goes ----
    click(&button(&ui, "Microphone: Realtek(R) Audio"));
    pump(&main);
    assert_eq!(ui.get_page_title(), "Microphone");
    assert!(main.home().is_none(), "the page's state goes with it");
    assert!(with_role(&ui, "Status: Ready for dictation", AccessibleRole::Button).is_none());
    home(&main);
    button(&ui, "Replacements: 0").invoke_accessible_default_action();
    pump(&main);
    assert_eq!(ui.get_page_title(), "Words");
    home(&main);
    button(&ui, "All hotkeys").invoke_accessible_default_action();
    pump(&main);
    assert_eq!(ui.get_page_title(), "Hotkeys");
    home(&main);

    // ---- the last transcript's buttons, by mouse and by keyboard ----
    // While Insert runs (held here), it says so and the three wait.
    fixture.hold("paste-last");
    click(&button(&ui, "Insert into focused app"));
    drain();
    assert_eq!(
        button(&ui, "Inserting...").accessible_enabled(),
        Some(false)
    );
    assert_eq!(
        button(&ui, "Copy to clipboard").accessible_enabled(),
        Some(false)
    );
    fixture.release();
    pump(&main);
    assert_eq!(count(&fixture, "paste-last"), 1);
    assert_eq!(
        button(&ui, "Copy to clipboard").accessible_enabled(),
        Some(true)
    );
    click(&button(&ui, "Copy to clipboard"));
    pump(&main);
    assert_eq!(count(&fixture, "copy-last"), 1);
    // Shift+Tab from Copy is Insert; Space.
    shift_tab(&ui);
    press(&ui, " ");
    pump(&main);
    assert_eq!(count(&fixture, "paste-last"), 2, "{:?}", fixture.calls());
    // Shift+Tab from Insert is the last setup cell; Enter opens its page.
    shift_tab(&ui);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(ui.get_page_title(), "Microphone");
    home(&main);
    // Tab from Copy is Clear; Enter.
    click(&button(&ui, "Copy to clipboard"));
    pump(&main);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(count(&fixture, "clear-last"), 1);
    assert!(!says(&ui, LAST_TEXT));
    assert!(says(
        &ui,
        "Your last dictation shows up here, ready to paste again."
    ));
    assert_eq!(
        button(&ui, "Insert into focused app").accessible_enabled(),
        Some(false)
    );

    // ---- a setup fix; a refused one goes back and says why ----
    fixture.set_scene("warnings");
    main.navigate(Page::About);
    pump(&main);
    home(&main);
    assert_eq!(
        count(&fixture, "gpu"),
        1,
        "the probe runs while the GPU is off"
    );
    button(&ui, "GPU: Off");
    assert!(says(
        &ui,
        "Toggle dictation: ~ (tilde). Not registered. Another app may already use this shortcut."
    ));
    assert!(says(
        &ui,
        "One hotkey isn't working. Another app may use it."
    ));
    assert_eq!(
        live(
            &ui,
            "One hotkey isn't working. Another app may use it.",
            AccessibleRole::Text
        ),
        Some(AccessibleLiveness::Polite),
        "the note is a status"
    );
    fixture.fail_next("set", "The settings could not be saved.");
    click(&button(&ui, "Turn on GPU"));
    pump(&main);
    assert!(fixture.calls().contains(&"set gpuAcceleration".to_string()));
    assert_eq!(
        fixture.state().settings.gpu_acceleration,
        GpuAcceleration::Off
    );
    button(&ui, "GPU: Off");
    assert!(says(&ui, "The settings could not be saved."));
    assert_eq!(
        live(
            &ui,
            "The settings could not be saved.",
            AccessibleRole::Text
        ),
        Some(AccessibleLiveness::Assertive),
        "the error line is read out at once"
    );
    let reads = count(&fixture, "dashboard");
    button(&ui, "Refresh").invoke_accessible_default_action();
    pump(&main);
    assert_eq!(
        count(&fixture, "dashboard"),
        reads + 1,
        "Refresh reads again"
    );
    // The cell itself opens its page.
    click(&button(&ui, "GPU: Off"));
    pump(&main);
    assert_eq!(ui.get_page_title(), "Models & language");
    home(&main);
    // The keyboard's place survives a change of what the page shows (its
    // lists are updated in place): Shift+Tab from Insert is "Turn on Live
    // transcription"; an event comes and the read after it changes another
    // cell; Enter still reaches the link.
    click(&button(&ui, "Copy to clipboard"));
    pump(&main);
    shift_tab(&ui);
    shift_tab(&ui);
    fixture.edit(|s| s.settings.vocabulary_prompt = "Scribe ".repeat(10));
    state.apply(&status(AppStatus::Idle));
    pump(&main);
    button(&ui, "Custom words: 69 / 450");
    press(&ui, Key::Return);
    pump(&main);
    assert!(
        fixture
            .calls()
            .contains(&"set incrementalTranscriptionEnabled".to_string()),
        "{:?}",
        fixture.calls()
    );
    assert!(fixture.state().settings.incremental_transcription_enabled);
    button(&ui, "Live transcription: On");

    // ---- the saved microphone is gone: "Make this my microphone" ----
    fixture.set_scene("fallback");
    main.navigate(Page::About);
    pump(&main);
    home(&main);
    let mic = button(&ui, "Microphone: Realtek(R) Audio");
    assert_eq!(
        mic.accessible_description().as_deref(),
        Some("Open Microphone. Saved mic not connected")
    );
    button(&ui, "Make this my microphone").invoke_accessible_default_action();
    pump(&main);
    assert_eq!(
        fixture.state().settings.selected_mic_id.as_deref(),
        Some("default")
    );
    assert!(with_role(&ui, "Make this my microphone", AccessibleRole::Button).is_none());

    // ---- no model: the banner's button opens Models & language ----
    fixture.set_scene("no-model");
    main.navigate(Page::About);
    pump(&main);
    home(&main);
    assert_eq!(
        live(
            &ui,
            "Download a model to start dictating",
            AccessibleRole::Groupbox
        ),
        Some(AccessibleLiveness::Assertive),
        "the banner is an alert"
    );
    button(&ui, "Get a model").invoke_accessible_default_action();
    pump(&main);
    assert_eq!(ui.get_page_title(), "Models & language");

    // ---- never "Ready for dictation" when a dictation could not work: the
    // Status card says what is needed and opens the page that has it ----
    for (scene, status, banner, opens) in [
        (
            "first-run",
            "Needs a model",
            "Get a model",
            "Models & language",
        ),
        (
            "downloading",
            "Getting the model",
            "See progress",
            "Models & language",
        ),
        (
            "other-model",
            "Needs a model",
            "Choose a model",
            "Models & language",
        ),
        ("no-microphone", "No microphone", "", "Microphone"),
    ] {
        fixture.set_scene(scene);
        main.navigate(Page::About);
        pump(&main);
        home(&main);
        assert!(
            with_role(&ui, "Status: Ready for dictation", AccessibleRole::Button).is_none(),
            "{scene}"
        );
        if !banner.is_empty() {
            button(&ui, banner);
        }
        button(&ui, &format!("Status: {status}")).invoke_accessible_default_action();
        pump(&main);
        assert_eq!(ui.get_page_title(), opens, "{scene}");
    }
    // ---- usage stats turned off: the card says so, and turns them on ----
    fixture.set_scene("stats-off");
    main.navigate(Page::About);
    pump(&main);
    home(&main);
    assert!(with_role(&ui, "Usage stats", AccessibleRole::Groupbox).is_some());
    assert!(says(&ui, "Usage stats are off."));
    let reads = count(&fixture, "dashboard");
    button(&ui, "Turn on").invoke_accessible_default_action();
    pump(&main);
    assert!(
        fixture.calls().contains(&"set keepUsageStats".to_string()),
        "{:?}",
        fixture.calls()
    );
    assert!(fixture.state().settings.keep_usage_stats);
    assert_eq!(
        count(&fixture, "dashboard"),
        reads + 1,
        "its days are read once they are kept"
    );
    assert!(with_role(&ui, "Your last 6 months", AccessibleRole::Groupbox).is_some());

    // ---- the days alone could not be read: no card, and all the rest ----
    fixture.set_scene("default");
    fixture.edit(|s| s.days = None);
    main.navigate(Page::About);
    pump(&main);
    home(&main);
    button(&ui, "Status: Ready for dictation");
    assert!(main.home().unwrap().model().half_year.is_none());

    fixture.set_scene("default");
    main.navigate(Page::About);
    pump(&main);
    home(&main);

    // ---- the first read fails or panics: the error line and Refresh, never
    // a page that stays blank ----
    for broken in ["fail", "panic"] {
        main.navigate(Page::About);
        pump(&main);
        if broken == "fail" {
            fixture.fail_next("dashboard", "The dashboard could not be read.");
        } else {
            fixture.panic_next("dashboard");
        }
        home(&main);
        let text = if broken == "fail" {
            "The dashboard could not be read."
        } else {
            "Something went wrong."
        };
        assert!(says(&ui, text), "{broken}: the error line");
        assert!(
            with_role(&ui, "Status: Ready for dictation", AccessibleRole::Button).is_none(),
            "{broken}: nothing read yet is shown"
        );
        button(&ui, "Refresh").invoke_accessible_default_action();
        pump(&main);
        button(&ui, "Status: Ready for dictation");
        assert!(!says(&ui, text), "{broken}: the read clears it");
    }

    // ---- a dictation's words follow the engine's events ----
    fixture.edit(|s| s.status = AppStatus::Recording);
    state.apply(&status(AppStatus::Recording));
    state.apply(&CoreEvent::PartialTranscript(PartialTranscriptEvent {
        session_id: "s1".into(),
        text: "Invented live words".into(),
        segments: 1,
        finalized: false,
    }));
    pump(&main);
    button(&ui, "Status: Capturing audio");
    assert!(says(&ui, "Invented live words"));
    assert_eq!(
        live(&ui, "Invented live words", AccessibleRole::Text),
        Some(AccessibleLiveness::Polite),
        "the live words are read out as they come"
    );
    assert!(!says(&ui, LAST_TEXT), "the live card takes its place");
    fixture.edit(|s| s.status = AppStatus::Idle);
    state.apply(&status(AppStatus::Idle));
    pump(&main);
    button(&ui, "Status: Ready for dictation");
    assert!(!says(&ui, "Invented live words"));
    assert!(says(&ui, LAST_TEXT));

    // ---- the page's state goes when the window closes ----
    main.close();
    pump(&main);
    assert!(!main.is_open());
    assert!(main.home().is_none());

    // ---- a proof run's requests (`--frame-proof`, scripts/home.ps1) ----
    let dir = tempfile::tempdir().unwrap();
    let proof = MainWindow::new(true, Arc::new(ShellState::new()), Some(dir.path().into()));
    proof.open_without_focus().unwrap();
    let ui = proof.window().unwrap();
    pump(&proof);
    let request = |line: &str| {
        std::fs::write(dir.path().join(scribe_native::window::REQUEST_FILE), line).unwrap();
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(250));
        slint::platform::update_timers_and_animations();
        pump(&proof);
    };
    request("home warnings");
    button(&ui, "Custom words: 489 / 450");
    // Another window changes the custom words, and an event follows: the
    // page reads again, and the cell says so.
    request("home-words 10");
    button(&ui, "Custom words: 69 / 450");
    request("home dictating");
    request("home-live");
    assert!(says(&ui, scribe_native::pages::home::fixtures::LIVE_TEXT));
    let journal =
        std::fs::read_to_string(dir.path().join(scribe_native::window::HOME_CALLS_FILE)).unwrap();
    assert!(journal.lines().any(|l| l == "dashboard"), "{journal}");
    assert!(
        !journal.contains(LAST_TEXT) && !journal.contains("ferns"),
        "the journal holds no transcript's words: {journal}"
    );
    proof.close();
    pump(&proof);
}
