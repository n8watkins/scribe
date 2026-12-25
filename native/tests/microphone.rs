//! The Microphone page in the main window on Slint's headless platform, on
//! the fixture engine and player (no microphone, no sound): every control
//! by the accessibility tree (as a screen reader or a click reaches it),
//! by the keyboard (Tab, Space, Enter, the arrow keys) and by the mouse
//! (clicks): the microphone choice reaches the engine and the devices are
//! read again, Record test and Play test with their busy words, the three
//! switches and "Advanced timing" with its fields and "More", a refused
//! save and the error lines with Refresh, and the page's state goes when
//! the page closes. One test, so the testing backend is set up once.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_native::{
    nav::Page,
    pages::microphone::{engine::Switch, fixtures::FixtureMicrophone},
    state::ShellState,
    window::MainWindow,
};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
type Ui = scribe_native::ui::ScribeWindow;

/// Lets the page's engine thread finish, then runs what it queued for the
/// interface thread, as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..3 {
        if let Some(page) = main.microphone() {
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
}

/// The same, without waiting on the engine thread (a test clip holds it).
fn pump_ui() {
    for _ in 0..3 {
        slint::invoke_from_event_loop(|| {
            let _ = slint::quit_event_loop();
        })
        .unwrap();
        slint::run_event_loop().unwrap();
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
        slint::platform::update_timers_and_animations();
    }
}

fn with_role(ui: &Ui, label: &str, role: AccessibleRole) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label).find(|e| e.accessible_role() == Some(role))
}

fn button(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Button).unwrap_or_else(|| panic!("the {label} button"))
}

fn switch(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Switch).unwrap_or_else(|| panic!("the {label} switch"))
}

fn says(ui: &Ui, text: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, text)
        .any(|e| e.accessible_role() == Some(AccessibleRole::Text))
}

fn press(ui: &Ui, text: impl Into<slint::SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

fn click(e: &ElementHandle) {
    e.mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

fn heard(engine: &FixtureMicrophone, call: &str) -> bool {
    engine.calls().iter().any(|c| c == call)
}

fn count(engine: &FixtureMicrophone, call: &str) -> usize {
    engine.calls().iter().filter(|c| *c == call).count()
}

fn tabs(ui: &Ui, n: usize) {
    for _ in 0..n {
        press(ui, Key::Tab);
    }
}

#[test]
fn the_microphone_page_works_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
    let engine = Arc::new(FixtureMicrophone::new(None));
    engine.set_record_ms(20);
    main.use_microphone(engine.clone(), engine.player());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    ui.window().set_size(slint::LogicalSize::new(1120.0, 760.0));
    assert!(main.microphone().is_none(), "no page state before it opens");
    main.navigate(Page::Microphone);
    pump(&main);
    assert!(main.microphone().is_some());
    assert_eq!(ui.get_page_title(), "Microphone");
    assert!(heard(&engine, "settings"));
    assert!(heard(&engine, "microphones"));

    // ---- the two cards and what the Input card says ----
    for card in ["Input", "Recording"] {
        assert!(
            with_role(&ui, card, AccessibleRole::Groupbox).is_some(),
            "the {card} card"
        );
    }
    assert!(says(&ui, "Ready"));
    assert!(says(&ui, "Default input device (Realtek(R) Audio)"));
    let select = with_role(&ui, "Microphone", AccessibleRole::Combobox).expect("the drop-down");
    assert_eq!(
        select.accessible_value().as_deref(),
        Some("Default input device (Realtek(R) Audio)")
    );
    assert!(
        button(&ui, "Play test").accessible_enabled() == Some(false),
        "nothing to play before a test"
    );

    // ---- the microphone by keyboard: Shift+Tab back to it from the first
    // switch (Play test is off, so not a stop), the arrow keys choose ----
    click(&switch(&ui, "Silence trim"));
    pump(&main);
    click(&switch(&ui, "Silence trim"));
    pump(&main);
    assert!(engine.stored().silence_trim, "clicked off and on again");
    press(&ui, Key::Backtab);
    press(&ui, Key::Backtab);
    let reads = count(&engine, "microphones");
    press(&ui, Key::DownArrow);
    pump(&main);
    assert!(
        heard(&engine, "set selectedMicId=default"),
        "{:?}",
        engine.calls()
    );
    assert_eq!(engine.stored().selected_mic_id.as_deref(), Some("default"));
    assert!(
        count(&engine, "microphones") > reads,
        "the devices are read again"
    );
    press(&ui, Key::DownArrow);
    pump(&main);
    assert!(heard(&engine, "set selectedMicId=usb"));
    assert!(says(&ui, "Headset Microphone (HyperX Cloud II)"));
    // One at a time: the page takes no change while a save is running.
    press(&ui, Key::UpArrow);
    pump(&main);
    press(&ui, Key::UpArrow);
    pump(&main);
    assert_eq!(engine.stored().selected_mic_id, None, "back to the default");

    // ---- Record test by mouse, then Play test by keyboard ----
    engine.hold();
    click(&button(&ui, "Record test"));
    pump_ui();
    let testing = button(&ui, "Testing...");
    assert_eq!(testing.accessible_enabled(), Some(false));
    assert_eq!(button(&ui, "Play test").accessible_enabled(), Some(false));
    engine.release();
    pump(&main);
    assert!(heard(&engine, "record 1600"));
    assert_eq!(button(&ui, "Play test").accessible_enabled(), Some(true));
    engine.player().set_hold(true);
    // The click left the focus on Record test: one Tab reaches Play test.
    tabs(&ui, 1);
    press(&ui, " ");
    pump(&main);
    assert!(engine.player().calls().contains(&"play 1.6".to_string()));
    assert_eq!(button(&ui, "Playing...").accessible_enabled(), Some(false));
    engine.player().set_hold(false);

    // ---- a test the engine refuses: the error line, Refresh lists again ----
    let other = Arc::new(FixtureMicrophone::new(None));
    other.set_record_ms(5);
    main.use_microphone(other.clone(), other.player());
    main.navigate(Page::Home);
    pump(&main);
    main.navigate(Page::Microphone);
    pump(&main);
    other.fail_record("recording_failed", "raw");
    button(&ui, "Record test").invoke_accessible_default_action();
    pump(&main);
    assert!(says(
        &ui,
        "Recording failed. Check the selected microphone, then try again."
    ));
    assert!(says(&ui, "Needs attention"));
    assert_eq!(button(&ui, "Record test").accessible_enabled(), Some(false));
    let reads = count(&other, "microphones");
    click(&button(&ui, "Refresh"));
    pump(&main);
    assert_eq!(count(&other, "microphones"), reads + 1);
    assert!(says(&ui, "Ready"));
    // An off microphone: the engine said so; the page says nothing.
    other.fail_record("microphone_muted", "Your microphone is muted in Windows.");
    button(&ui, "Record test").invoke_accessible_default_action();
    pump(&main);
    assert!(!says(&ui, "Your microphone is muted in Windows."));
    assert!(says(&ui, "Ready"));
    let engine = other;

    // ---- the three switches: by mouse, by keyboard ----
    click(&switch(&ui, "Silence trim"));
    pump(&main);
    assert!(heard(&engine, "set silenceTrimEnabled=false"));
    assert_eq!(
        switch(&ui, "Silence trim").accessible_checked(),
        Some(false)
    );
    // From the clicked switch, the next Tab is the next switch.
    tabs(&ui, 1);
    press(&ui, " ");
    pump(&main);
    assert!(heard(&engine, "set silenceAutoStopEnabled=false"));
    switch(&ui, "Live transcription").invoke_accessible_default_action();
    pump(&main);
    assert!(heard(&engine, "set incrementalTranscriptionEnabled=false"));

    // ---- Advanced timing: closed, then opened by keyboard ----
    assert!(with_role(&ui, "Split on pause", AccessibleRole::Switch).is_none());
    // The screen reader's action focused Live transcription (as a key
    // would have): one Tab reaches the summary.
    tabs(&ui, 1);
    press(&ui, Key::Return);
    pump(&main);
    let split = switch(&ui, "Split on pause");
    assert_eq!(split.accessible_enabled(), Some(false), "off: Live is off");
    assert!(says(&ui, "Off because Live transcription is off."));
    assert!(says(&ui, "Off because Auto-stop on silence is off."));
    let field = |label: &str| {
        with_role(&ui, label, AccessibleRole::TextInput).unwrap_or_else(|| {
            let roles: Vec<_> = ElementHandle::find_by_accessible_label(&ui, label)
                .map(|e| e.accessible_role())
                .collect();
            panic!("{label}: {roles:?}")
        })
    };
    assert_eq!(
        field("Auto-stop pause length in milliseconds").accessible_enabled(),
        Some(false)
    );
    // Turning Live and Auto-stop on again makes them take input.
    switch(&ui, "Live transcription").invoke_accessible_default_action();
    pump(&main);
    switch(&ui, "Auto-stop on silence").invoke_accessible_default_action();
    pump(&main);
    assert_eq!(
        switch(&ui, "Split on pause").accessible_enabled(),
        Some(true)
    );
    click(&switch(&ui, "Split on pause"));
    pump(&main);
    assert!(heard(&engine, "set segmentPauseEnabled=false"));
    assert!(says(&ui, "Off because Split on pause is off."));

    // ---- a field: typed, digits only, saved within its bounds on Enter ----
    // (A window tall enough for the open card: a control the page has
    // scrolled out of view is not in the tree the tests search.)
    ui.window()
        .set_size(slint::LogicalSize::new(1120.0, 1300.0));
    pump(&main);
    let hard = field("Hard stop length in milliseconds");
    assert_eq!(hard.accessible_value().as_deref(), Some("1800000"));
    click(&hard);
    hard.set_accessible_value("12x");
    pump(&main);
    assert_eq!(
        field("Hard stop length in milliseconds")
            .accessible_value()
            .as_deref(),
        Some("12"),
        "digits only"
    );
    assert!(says(&ui, "≈ 0 s"));
    press(&ui, Key::Return);
    pump(&main);
    assert!(
        heard(&engine, "set recordingCeilingMs=60000"),
        "{:?}",
        engine.calls()
    );
    assert_eq!(
        field("Hard stop length in milliseconds")
            .accessible_value()
            .as_deref(),
        Some("60000")
    );
    // Leaving a field saves it too.
    let longest = field("Maximum phrase length before forced split, in milliseconds");
    click(&longest);
    longest.set_accessible_value("20000");
    pump(&main);
    press(&ui, Key::Tab);
    pump(&main);
    assert!(
        heard(&engine, "set segmentMaxMs=20000"),
        "{:?}",
        engine.calls()
    );

    // ---- "More" shows the rest of a description ----
    // Each named after its setting, as today's `aria-label`.
    for setting in [
        "Split on pause",
        "Pause before splitting (ms)",
        "Longest phrase (ms)",
        "Silence stops any recording after (ms)",
        "Hard stop (ms)",
    ] {
        assert!(
            with_role(
                &ui,
                &format!("More about {setting}"),
                AccessibleRole::Button
            )
            .is_some(),
            "More about {setting}"
        );
    }
    click(&button(&ui, "More about Split on pause"));
    pump(&main);
    assert!(with_role(&ui, "More about Split on pause", AccessibleRole::Button).is_none());
    let row = with_role(&ui, "Split on pause", AccessibleRole::Groupbox).unwrap();
    assert!(
        row.accessible_description()
            .is_some_and(|d| d.contains("Off: phrases split only")),
        "{:?}",
        row.accessible_description()
    );

    // ---- a refused save: the setting goes back, the page's error line ----
    engine.fail_next("The settings could not be saved.");
    switch(&ui, "Silence trim").invoke_accessible_default_action();
    pump(&main);
    assert_eq!(
        switch(&ui, "Silence trim").accessible_checked(),
        Some(false)
    );
    assert!(says(&ui, "The settings could not be saved."));
    let reads = count(&engine, "settings");
    let refreshes: Vec<_> = ElementHandle::find_by_accessible_label(&ui, "Refresh")
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .collect();
    assert_eq!(refreshes.len(), 1);
    refreshes[0].invoke_accessible_default_action();
    pump(&main);
    assert_eq!(count(&engine, "settings"), reads + 1);

    // ---- a test clip that ends after the page closed draws nothing on the
    // page opened next ----
    ui.window().set_size(slint::LogicalSize::new(1120.0, 760.0));
    pump(&main);
    engine.set_record_ms(5);
    engine.hold();
    button(&ui, "Record test").invoke_accessible_default_action();
    pump_ui();
    assert!(with_role(&ui, "Testing...", AccessibleRole::Button).is_some());
    let old = main.microphone().expect("the open page");
    main.navigate(Page::Home);
    pump_ui();
    main.navigate(Page::Microphone);
    pump_ui();
    engine.release();
    old.wait_idle();
    assert!(old.model().has_clip, "the old page's test ended");
    drop(old);
    pump(&main);
    assert_eq!(
        button(&ui, "Play test").accessible_enabled(),
        Some(false),
        "the new page has no clip of its own"
    );
    assert!(with_role(&ui, "Record test", AccessibleRole::Button).is_some());

    // ---- the microphone by mouse: a click on an option of the open list
    // saves it ----
    let saves = count(&engine, "set selectedMicId=usb");
    click(&with_role(&ui, "Microphone", AccessibleRole::Combobox).expect("the drop-down"));
    pump(&main);
    let option = with_role(
        &ui,
        "Headset Microphone (HyperX Cloud II)",
        AccessibleRole::ListItem,
    )
    .expect("the headset in the open list");
    click(&option);
    pump(&main);
    assert_eq!(
        count(&engine, "set selectedMicId=usb"),
        saves + 1,
        "a click on the headset saves it: {:?}",
        engine.calls()
    );
    assert!(says(&ui, "Headset Microphone (HyperX Cloud II)"));

    // ---- the page's state goes with the page ----
    let _ = Switch::ALL;
    main.navigate(Page::Home);
    pump(&main);
    assert!(main.microphone().is_none());
    assert!(with_role(&ui, "Record test", AccessibleRole::Button).is_none());
    main.navigate(Page::Microphone);
    pump(&main);
    assert!(main.microphone().is_some());
    assert!(
        with_role(&ui, "Split on pause", AccessibleRole::Switch).is_none(),
        "Advanced timing starts closed"
    );
    main.close();
    pump(&main);
    assert!(!main.is_open());
    assert!(main.microphone().is_none());
}
