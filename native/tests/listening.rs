//! The Listening page and its setup in the main window on Slint's headless
//! platform, on the fixture engine (no microphone, nothing real saved or
//! deleted): every row by the accessibility tree, the mouse and the keyboard,
//! what asks first and what a refusal says; the setup's four steps with Tab
//! kept inside, nothing going on before everyone agrees, and nothing stored
//! when it is left halfway; the room test closing its microphone however it
//! is left, and its words gone from the window; and the Timeline's "Set up
//! listening". One test, so the testing backend is set up once.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_core::ambient::pages::SET_UP_ROUTE;
use scribe_native::{
    nav::Page,
    pages::history::fixtures::FixturePlayer,
    pages::listening::{
        engine::{RoomState, Speech, Status},
        fixtures::{FixtureListening, HEARD, LIST_FAILURE, READ_FAILURE, room_named},
    },
    pages::timeline::fixtures::{FixtureTimeline, Scene},
    state::ShellState,
    ui::ListeningData,
    window::{MainWindow, Way},
};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};

type Ui = scribe_native::ui::ScribeWindow;

/// Lets the page's engine threads finish, then runs what they queued for the
/// interface thread, as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..3 {
        if let Some(page) = main.listening() {
            page.wait_idle();
        }
        if let Some(page) = main.timeline() {
            page.wait_idle();
        }
        pump_ui();
    }
}

/// The same, without waiting for the engine threads (a held delete).
fn pump_ui() {
    slint::invoke_from_event_loop(|| {
        let _ = slint::quit_event_loop();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(60));
    slint::platform::update_timers_and_animations();
}

fn with_role(ui: &Ui, label: &str, role: AccessibleRole) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label).find(|e| e.accessible_role() == Some(role))
}

fn button(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Button).unwrap_or_else(|| panic!("the {label} button"))
}

/// Whether the button is there and can be used.
fn usable(ui: &Ui, label: &str) -> bool {
    with_role(ui, label, AccessibleRole::Button)
        .is_some_and(|button| button.accessible_enabled() != Some(false))
}

fn switch(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Switch).unwrap_or_else(|| panic!("the {label} switch"))
}

fn is_on(ui: &Ui, label: &str) -> bool {
    switch(ui, label).accessible_checked() == Some(true)
}

fn list(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Combobox).unwrap_or_else(|| panic!("the {label} list"))
}

fn chosen(ui: &Ui, label: &str) -> String {
    list(ui, label)
        .accessible_value()
        .unwrap_or_default()
        .to_string()
}

fn says(ui: &Ui, label: &str) -> bool {
    with_role(ui, label, AccessibleRole::Text).is_some()
}

/// What the row `label` says under its name.
fn line(ui: &Ui, label: &str) -> String {
    with_role(ui, label, AccessibleRole::Groupbox)
        .unwrap_or_else(|| panic!("the {label} row"))
        .accessible_description()
        .unwrap_or_default()
        .to_string()
}

/// Which step of the setup is open.
fn step(ui: &Ui) -> Option<i32> {
    let open: Vec<i32> = [
        "Listen all day",
        "Other people",
        "What is kept",
        "Room test",
    ]
    .into_iter()
    .zip(1..)
    .filter(|(title, number)| {
        let name = format!("{title}, step {number} of 4");
        with_role(ui, &name, AccessibleRole::Groupbox).is_some()
    })
    .map(|(_, number)| number)
    .collect();
    assert!(open.len() < 2, "two steps are open: {open:?}");
    open.first().copied()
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
    // Apart from the click before it, so two clicks are never one double
    // click.
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(800));
    e.mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

fn count(engine: &FixtureListening, call: &str) -> usize {
    engine.calls().iter().filter(|c| *c == call).count()
}

/// Every call that changes or deletes something, or opens a microphone.
fn acts(engine: &FixtureListening) -> Vec<String> {
    let reads = ["settings", "microphones"];
    engine
        .calls()
        .into_iter()
        .filter(|call| !reads.contains(&call.as_str()))
        .collect()
}

/// The page opened fresh on `scene`.
fn fresh(main: &MainWindow, engine: &FixtureListening, scene: &str) {
    assert!(engine.set_scene(scene), "{scene}");
    main.navigate(Page::Home);
    pump(main);
    main.navigate(Page::Listening);
    pump(main);
}

/// Goes through the first steps to the room test, by mouse.
fn to_the_room_test(main: &MainWindow, ui: &Ui) {
    click(&switch(ui, "Listen all day"));
    pump(main);
    click(&button(ui, "Next"));
    pump(main);
    click(
        &with_role(
            ui,
            "Everyone I record will know and agree first",
            AccessibleRole::Checkbox,
        )
        .expect("the check box"),
    );
    pump(main);
    click(&button(ui, "Next"));
    pump(main);
    click(&button(ui, "Next"));
    pump(main);
    assert_eq!(step(ui), Some(4));
}

#[test]
fn the_listening_page_works_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
    let engine = Arc::new(FixtureListening::new(None));
    main.use_listening(engine.clone());
    main.use_timeline(
        Arc::new(FixtureTimeline::showing(Scene::Off)),
        Arc::new(FixturePlayer::new(None, true)),
    );
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    ui.window().set_size(slint::LogicalSize::new(1120.0, 760.0));
    assert!(main.listening().is_none(), "no page state before it opens");

    before_the_setup(&main, &ui, &engine);
    left_halfway(&main, &ui, &engine);
    the_whole_setup(&main, &ui, &engine);
    every_row(&main, &ui, &engine);
    what_asks_first(&main, &ui, &engine);
    delete_all(&main, &ui, &engine);
    what_it_says(&main, &ui, &engine);
    calls(&main, &ui, &engine);
    from_the_timeline(&main, &ui, &engine);
}

fn before_the_setup(main: &MainWindow, ui: &Ui, engine: &FixtureListening) {
    main.navigate(Page::Listening);
    pump(main);
    assert_eq!(ui.get_page_title(), "Listening");
    for card in ["Listening", "What is kept", "Calls"] {
        assert!(
            with_role(ui, card, AccessibleRole::Groupbox).is_some(),
            "the {card} card"
        );
    }
    assert!(!is_on(ui, "Listen all day"));
    assert_eq!(
        line(ui, "Listen all day"),
        "Not set up yet. Turn it on to go through the setup."
    );
    // Every setting as it starts out.
    assert!(is_on(ui, "Start listening when Scribe starts"));
    assert_eq!(chosen(ui, "Microphone"), "Same as dictation");
    assert_eq!(chosen(ui, "When I'm not using the PC"), "Ask, then pause");
    assert!(is_on(ui, "Show the listening mark"));
    assert!(is_on(ui, "Sound when the microphone opens"));
    assert!(is_on(ui, "Save audio"));
    assert_eq!(chosen(ui, "Keep text and audio"), "Forever");
    assert_eq!(chosen(ui, "When I delete in History"), "Ask");
    assert!(usable(ui, "Delete all"));
    assert!(!is_on(ui, "Ask to record calls"));
    assert_eq!(acts(engine), Vec::<String>::new());
}

fn left_halfway(main: &MainWindow, ui: &Ui, engine: &FixtureListening) {
    // The switch opens the setup and stays off.
    click(&switch(ui, "Listen all day"));
    pump(main);
    assert_eq!(step(ui), Some(1));
    assert!(!is_on(ui, "Listen all day"));
    assert!(says(ui, "Ctrl Alt L turns listening off and on."));

    // Next has the focus; Tab stays inside.
    press(ui, Key::Tab);
    press(ui, Key::Tab);
    press(ui, Key::Return);
    pump(main);
    assert_eq!(step(ui), Some(2));

    // Nothing goes on before everyone agrees: not Next, by mouse or by a
    // screen reader, nor by keyboard, where it is no stop.
    let agree = "Everyone I record will know and agree first";
    assert!(!usable(ui, "Next"));
    click(&button(ui, "Next"));
    button(ui, "Next").invoke_accessible_default_action();
    pump(main);
    assert_eq!(step(ui), Some(2));
    let ticked = |ui: &Ui| {
        with_role(ui, agree, AccessibleRole::Checkbox)
            .expect("the check box")
            .accessible_checked()
            == Some(true)
    };
    // The check box, Back, and round to the check box again.
    press(ui, Key::Tab);
    press(ui, Key::Tab);
    press(ui, " ");
    pump(main);
    assert!(ticked(ui), "Space ticks it");
    assert!(usable(ui, "Next"));
    press(ui, " ");
    pump(main);
    assert!(!ticked(ui) && !usable(ui, "Next"), "and unticks it");
    press(ui, " ");
    press(ui, Key::Backtab);
    pump(main);
    press(ui, Key::Return);
    pump(main);
    assert_eq!(step(ui), Some(3), "Shift+Tab went back to Next");

    // What is kept: chosen here, and saved nowhere yet.
    let own = |ui: &Ui, label: &str, role: AccessibleRole| {
        // The page's own row of that name is behind the setup.
        ElementHandle::find_by_accessible_label(ui, label)
            .filter(|e| e.accessible_role() == Some(role))
            .last()
            .unwrap_or_else(|| panic!("the setup's {label}"))
    };
    click(&own(ui, "Save audio", AccessibleRole::Switch));
    pump(main);
    let model = |main: &MainWindow| main.listening().unwrap().model();
    assert!(!model(main).setup.unwrap().saves_audio);
    assert_eq!(
        own(ui, "Save audio", AccessibleRole::Groupbox)
            .accessible_description()
            .as_deref(),
        Some("Each recording is deleted once its text is ready.")
    );
    // From the switch, the next stop is the list.
    press(ui, Key::Tab);
    press(ui, Key::DownArrow);
    pump(main);
    assert_eq!(model(main).setup.unwrap().keep_days, Some(30));
    press(ui, Key::Tab);
    press(ui, Key::Return);
    pump(main);
    assert_eq!(count(engine, "open drive encryption"), 1);
    // Back, and the ticked box is as it was.
    click(&button(ui, "Back"));
    pump(main);
    assert_eq!(step(ui), Some(2));
    assert!(ticked(ui));
    click(&button(ui, "Next"));
    pump(main);
    assert!(!model(main).setup.unwrap().saves_audio, "still as chosen");

    // The room test opens the microphone with its step, and no sooner.
    assert_eq!(count(engine, "room test"), 0);
    engine.set_room(RoomState::Listening, 0.4);
    click(&button(ui, "Next"));
    pump(main);
    assert_eq!(step(ui), Some(4));
    assert_eq!(count(engine, "room test"), 1);
    assert!(says(ui, "Listening. Say a sentence."));
    let data = ui.global::<ListeningData>();
    assert!((data.get_level() - 0.4).abs() < 0.01, "the bar moves");
    engine.set_room(room_named("heard").unwrap(), 0.0);
    pump(main);
    assert!(says(ui, &format!("Scribe heard: {HEARD}")));
    assert_eq!(data.get_heard(), HEARD);

    // Escape: the microphone closes, the words are gone, nothing is stored.
    press(ui, Key::Escape);
    pump(main);
    assert_eq!(step(ui), None);
    assert_eq!(count(engine, "room test ends"), 1);
    assert_eq!(data.get_heard(), "");
    assert!(!is_on(ui, "Listen all day"));
    assert_eq!(
        acts(engine),
        ["open drive encryption", "room test", "room test ends"],
    );
    assert!(!engine.stored().set_up && engine.stored().saves_audio);

    // Opened again it starts over, with nothing agreed. Escape gives the
    // focus back to the switch.
    press(ui, " ");
    pump(main);
    assert_eq!(step(ui), Some(1));
    click(&button(ui, "Next"));
    pump(main);
    assert!(!ticked(ui));
    press(ui, Key::Escape);
    pump(main);

    // Leaving the page closes the microphone too.
    to_the_room_test(main, ui);
    assert_eq!(count(engine, "room test"), 2);
    main.navigate(Page::Home);
    pump(main);
    assert_eq!(count(engine, "room test ends"), 2);
    assert_eq!(data.get_heard(), "");
    main.navigate(Page::Listening);
    pump(main);
    assert_eq!(step(ui), None);
}

fn the_whole_setup(main: &MainWindow, ui: &Ui, engine: &FixtureListening) {
    engine.set_room(RoomState::Listening, 0.0);
    to_the_room_test(main, ui);
    // What a room test can end with, each said in its place.
    for (state, words) in [
        ("opening", "Opening the microphone…"),
        ("hearing", "Hearing you…"),
        ("writing", "Writing it down…"),
        (
            "nothing",
            "Scribe heard no words. Move the microphone closer or speak up, then try again.",
        ),
        (
            "muted",
            "No sound comes from your microphone. Check that it isn't muted.",
        ),
        ("no-microphone", "No microphone is connected."),
        ("no-model", "Scribe needs a speech model first."),
        ("no-text", "The speech model gave no answer. Try again."),
    ] {
        engine.set_room(room_named(state).unwrap(), 0.0);
        pump(main);
        assert!(says(ui, words), "{state}");
        assert!(usable(ui, "Start listening"), "{state}");
    }
    // "Try again" has the focus, so that Enter twice on Next starts nothing.
    let tests = count(engine, "room test");
    press(ui, Key::Return);
    pump(main);
    assert_eq!(count(engine, "room test"), tests + 1);
    assert_eq!(count(engine, "room test ends"), tests, "one at a time");

    // A refusal is said, and the setup stays.
    engine.fail_next("The disk is full.");
    click(&button(ui, "Start listening"));
    pump(main);
    assert_eq!(step(ui), Some(4));
    assert!(says(ui, "The disk is full."));
    assert!(!engine.stored().set_up);
    // The focus is on "Start listening", one stop after "Try again".
    press(ui, Key::Return);
    pump(main);
    assert_eq!(step(ui), None);
    assert_eq!(
        count(engine, "finish setup agreed=true audio=on keep=forever"),
        2
    );
    assert_eq!(count(engine, "room test ends"), tests + 1);
    assert!(engine.stored().set_up);
    assert!(is_on(ui, "Listen all day"));
    assert_eq!(
        line(ui, "Listen all day"),
        "Ctrl+Alt+L turns it off and on, in any app."
    );
}

fn every_row(main: &MainWindow, ui: &Ui, engine: &FixtureListening) {
    // By mouse the first, then on by Tab: the rows in their order.
    click(&switch(ui, "Listen all day"));
    pump(main);
    assert_eq!(count(engine, "turn off"), 1);
    assert!(!is_on(ui, "Listen all day"));
    press(ui, " ");
    pump(main);
    assert_eq!(count(engine, "turn on"), 1);
    assert!(is_on(ui, "Listen all day"));

    press(ui, Key::Tab);
    press(ui, " ");
    pump(main);
    assert_eq!(count(engine, "set listeningStartsWithScribe=false"), 1);
    assert!(!is_on(ui, "Start listening when Scribe starts"));

    press(ui, Key::Tab);
    press(ui, Key::DownArrow);
    pump(main);
    assert_eq!(count(engine, "set listeningMicId=\"default\""), 1);
    assert_eq!(chosen(ui, "Microphone"), "Realtek(R) Audio");
    press(ui, Key::UpArrow);
    pump(main);
    assert_eq!(count(engine, "set listeningMicId=null"), 1);
    assert_eq!(chosen(ui, "Microphone"), "Same as dictation");

    press(ui, Key::Tab);
    press(ui, Key::DownArrow);
    pump(main);
    assert_eq!(count(engine, "set listeningAsksWhenAway=false"), 1);
    assert_eq!(chosen(ui, "When I'm not using the PC"), "Keep listening");

    press(ui, Key::Tab);
    press(ui, " ");
    pump(main);
    assert_eq!(count(engine, "set showListeningMark=false"), 1);
    assert!(!is_on(ui, "Show the listening mark"));

    press(ui, Key::Tab);
    press(ui, " ");
    pump(main);
    assert_eq!(count(engine, "set listeningOpenSound=false"), 1);

    // The second card goes on from there.
    press(ui, Key::Tab);
    press(ui, " ");
    pump(main);
    assert!(ui.get_dialog_open(), "Save audio asks first");
    press(ui, Key::Escape);
    pump(main);

    // A refused save goes back and says why; Refresh takes the line away.
    engine.fail_next("The database is locked.");
    click(&switch(ui, "Sound when the microphone opens"));
    pump(main);
    assert!(says(ui, "The database is locked."));
    assert!(!is_on(ui, "Sound when the microphone opens"));
    click(&button(ui, "Refresh"));
    pump(main);
    assert!(!says(ui, "The database is locked."));
}

fn what_asks_first(main: &MainWindow, ui: &Ui, engine: &FixtureListening) {
    // Cancel has the focus, so Enter erases nothing, and the control shows
    // what is stored.
    let saved = |engine: &FixtureListening| count(engine, "set listeningSavesAudio=false");
    click(&switch(ui, "Save audio"));
    pump(main);
    assert!(ui.get_dialog_open() && ui.get_dialog().danger);
    assert_eq!(ui.get_dialog().title, "Stop saving audio?");
    assert!(
        ui.get_dialog()
            .message
            .contains("so do the recordings in History")
    );
    press(ui, Key::Return);
    pump(main);
    assert!(!ui.get_dialog_open());
    assert!(is_on(ui, "Save audio"));
    assert_eq!(saved(engine), 0);
    click(&switch(ui, "Save audio"));
    pump(main);
    press(ui, Key::Tab);
    press(ui, Key::Return);
    pump(main);
    assert_eq!(saved(engine), 1);
    assert!(!ui.get_dialog_open() && !is_on(ui, "Save audio"));
    // Its line says what is true as it stands.
    let (on, off) = (
        "About 85 MB for eight hours of talk.",
        "Each recording is deleted once its text is ready.",
    );
    assert_eq!(line(ui, "Save audio"), off);
    // On again erases nothing, so it doesn't ask.
    click(&switch(ui, "Save audio"));
    pump(main);
    assert!(!ui.get_dialog_open() && is_on(ui, "Save audio"));
    assert_eq!(line(ui, "Save audio"), on);

    press(ui, Key::Tab);
    press(ui, Key::DownArrow);
    pump(main);
    assert_eq!(ui.get_dialog().title, "Keep only 30 days?");
    assert!(ui.get_dialog_open() && ui.get_dialog().danger);
    assert_eq!(chosen(ui, "Keep text and audio"), "Forever");
    press(ui, Key::Tab);
    press(ui, Key::Return);
    pump(main);
    assert_eq!(count(engine, "set listeningKeepDays=30"), 1);
    assert_eq!(chosen(ui, "Keep text and audio"), "30 days");

    // What a later delete in History does erases nothing now.
    press(ui, Key::Tab);
    press(ui, Key::DownArrow);
    pump(main);
    assert!(!ui.get_dialog_open());
    assert_eq!(count(engine, "set deleteFromTimelineToo=\"never\""), 1);
    assert_eq!(chosen(ui, "When I delete in History"), "Never");
}

fn delete_all(main: &MainWindow, ui: &Ui, engine: &FixtureListening) {
    click(&button(ui, "Delete all"));
    pump(main);
    let dialog = ui.get_dialog();
    assert!(ui.get_dialog_open() && dialog.danger);
    assert_eq!(dialog.title, "Delete all listening data?");
    assert!(
        dialog
            .message
            .contains("Your dictations and notes in History stay")
    );
    press(ui, Key::Return);
    pump(main);
    assert!(!ui.get_dialog_open());
    assert_eq!(count(engine, "delete everything"), 0, "Enter is Cancel");

    // While it runs, no setting can be changed.
    engine.hold_delete(true);
    click(&button(ui, "Delete all"));
    pump(main);
    press(ui, Key::Tab);
    press(ui, Key::Return);
    for _ in 0..3 {
        pump_ui();
    }
    assert_eq!(button(ui, "Deleting…").accessible_enabled(), Some(false));
    assert_eq!(
        switch(ui, "Save audio").accessible_enabled(),
        Some(false),
        "the rows wait"
    );
    engine.hold_delete(false);
    pump(main);
    assert_eq!(count(engine, "deleted everything"), 1);
    assert!(!ui.get_dialog_open());
    assert!(usable(ui, "Delete all"));
    assert!(!is_on(ui, "Listen all day"), "it is off after it");
}

fn what_it_says(main: &MainWindow, ui: &Ui, engine: &FixtureListening) {
    for (scene, note) in [
        ("muted", "Hearing nothing: your microphone is muted."),
        (
            "guest",
            "Needs your answer: paused for a guest. The question is on the Timeline.",
        ),
        (
            "no-model",
            "There is no speech model yet, so no text appears. Get one on Models & language.",
        ),
        (
            "waits",
            "The text waits for your next dictation, because \"Keep the speech model loaded\" is off on Models & language.",
        ),
        (
            "unplugged",
            "The one you chose isn't connected. Until it is, Scribe uses your default microphone.",
        ),
        ("failing", LIST_FAILURE),
    ] {
        fresh(main, engine, scene);
        assert!(says(ui, note), "{scene}");
        assert!(is_on(ui, "Listen all day"), "{scene}");
        assert!(usable(ui, "Delete all"), "{scene}: the rest works");
    }
    // Turned off or on by its key: seen by itself.
    fresh(main, engine, "on");
    engine.set_status(Some(Status::Paused { until: None }));
    for _ in 0..10 {
        pump(main);
    }
    assert!(!is_on(ui, "Listen all day"));

    // Unreadable settings: nothing can be changed, and Refresh reads again.
    fresh(main, engine, "unreadable");
    assert!(says(ui, READ_FAILURE));
    assert!(!usable(ui, "Delete all"));
    engine.set_scene("off");
    click(&button(ui, "Refresh"));
    pump(main);
    assert!(usable(ui, "Delete all"));

    // A key of another name, and none.
    engine.set_key("");
    main.listening().unwrap().refresh();
    pump(main);
    assert_eq!(
        line(ui, "Listen all day"),
        "You can give it a key on the Hotkeys page."
    );
}

/// Recording calls has a switch of its own, which needs no setup.
fn calls(main: &MainWindow, ui: &Ui, engine: &FixtureListening) {
    engine.set_key("Ctrl+Alt+L");
    fresh(main, engine, "new");
    assert_eq!(
        line(ui, "Ask to record calls"),
        "Also when all-day listening is off."
    );
    assert!(says(
        ui,
        "Everyone on a call has to agree first. Muting yourself in the call app doesn't mute Scribe."
    ));
    // By keyboard it is the stop after "Delete all".
    click(&button(ui, "Delete all"));
    pump(main);
    press(ui, Key::Escape);
    pump(main);
    press(ui, Key::Tab);
    press(ui, " ");
    pump(main);
    assert_eq!(count(engine, "set callsAsk=true"), 1);
    assert!(is_on(ui, "Ask to record calls"));
    assert!(!is_on(ui, "Listen all day"));
    assert_eq!(step(ui), None);

    fresh(main, engine, "calls-cannot");
    let why = "Scribe can't ask about calls: Windows' microphone list is missing. Without that list Scribe can't tell when a call starts. Try again. If that doesn't help, restart your PC.";
    assert!(says(ui, why));
    click(&button(ui, "Try again"));
    pump(main);
    assert_eq!(count(engine, "try calls again"), 1);
    for _ in 0..10 {
        pump(main);
    }
    assert!(!says(ui, why));
    engine.set_key("");
}

fn from_the_timeline(main: &MainWindow, ui: &Ui, engine: &FixtureListening) {
    engine.set_scene("new");
    engine.set_speech(Speech::WaitsForDictation);
    main.navigate(Page::Timeline);
    pump(main);
    click(&button(ui, "Set up listening"));
    pump(main);
    assert_eq!(main.page(), Page::Listening);
    assert_eq!(step(ui), Some(1));
    press(ui, Key::Return);
    pump(main);
    assert_eq!(step(ui), Some(2));
    // "Not now" is on the first step only; a click beside leaves any.
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: slint::LogicalPosition::new(40.0, 700.0),
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: slint::LogicalPosition::new(40.0, 700.0),
        button: PointerEventButton::Left,
    });
    pump(main);
    assert_eq!(step(ui), None);
    assert!(!engine.stored().set_up);

    // The text that will wait is said before listening starts.
    engine.set_room(room_named("heard").unwrap(), 0.0);
    to_the_room_test(main, ui);
    pump(main);
    assert!(says(
        ui,
        "The text waits for your next dictation, because \"Keep the speech model loaded\" is off on Models & language."
    ));
    // The window closes: so does the microphone.
    let open = count(engine, "room test") - count(engine, "room test ends");
    assert_eq!(open, 1);
    main.close();
    slint::platform::update_timers_and_animations();
    assert_eq!(count(engine, "room test"), count(engine, "room test ends"));

    // The key's way to the setup, for a press that was on its way while the
    // setup was taken back: the window opens on it.
    assert!(!main.is_open());
    main.go(Way::of(Some(SET_UP_ROUTE), chrono::Utc::now()))
        .unwrap();
    pump(main);
    let ui = main.window().expect("the key opened it");
    assert_eq!(main.page(), Page::Listening);
    assert_eq!(step(&ui), Some(1));
    assert!(!engine.stored().set_up);
    main.close();
}
