//! The Local AI page in the main window on Slint's headless platform, on
//! the fixture engine (no model server is reached, no other app is
//! touched): the switch, the fields, More, Test connection and Transform
//! selection by mouse and by keyboard in today's order (Tab and Shift+Tab,
//! Shift held as Windows sends it), each field saved when it loses the
//! focus and not before, a refused save putting the old value back with
//! today's words on the error line, the three answers of Test connection,
//! what Local AI off shows, and the page's state (and a half-typed
//! instruction) going when the page closes while a typed field is saved.
//! One test, so the testing backend is set up once.

use std::sync::Arc;
use std::time::{Duration, Instant};

use i_slint_backend_testing::{AccessibleLiveness, AccessibleRole, ElementHandle};
use scribe_native::{
    nav::Page,
    pages::local_ai::fixtures::{DOWN_ERROR, FixtureLocalAi, Server},
    state::ShellState,
    ui::{LocalAiData, LocalAiMore},
    window::MainWindow,
};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
type Ui = scribe_native::ui::ScribeWindow;

/// Lets the page's threads finish, then runs what they queued for the
/// interface thread, as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..4 {
        if let Some(page) = main.local_ai() {
            page.wait_idle();
        }
        draw();
    }
}

/// The same while a call is held on purpose: the saves only.
fn pump_saves(main: &MainWindow) {
    for _ in 0..4 {
        if let Some(page) = main.local_ai() {
            page.wait_saves();
        }
        draw();
    }
}

fn draw() {
    slint::invoke_from_event_loop(|| {
        let _ = slint::quit_event_loop();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
    slint::platform::update_timers_and_animations();
}

fn with_role(ui: &Ui, label: &str, role: AccessibleRole) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label).find(|e| e.accessible_role() == Some(role))
}

fn button(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Button).unwrap_or_else(|| panic!("the {label} button"))
}

fn field(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::TextInput).unwrap_or_else(|| panic!("the {label} field"))
}

fn value(ui: &Ui, label: &str) -> String {
    field(ui, label)
        .accessible_value()
        .unwrap_or_default()
        .to_string()
}

fn switch(ui: &Ui) -> ElementHandle {
    with_role(ui, "Use local AI", AccessibleRole::Switch).expect("the Use local AI switch")
}

fn says(ui: &Ui, text: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, text)
        .any(|e| e.accessible_role() == Some(AccessibleRole::Text))
}

fn click(e: &ElementHandle) {
    // Apart from the click before it, so two clicks are never one double
    // click.
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(800));
    e.mock_single_click(PointerEventButton::Left);
    slint::platform::update_timers_and_animations();
}

fn press(ui: &Ui, text: impl Into<slint::SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

fn holding(ui: &Ui, key: Key, then: impl FnOnce()) {
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
    then();
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
}

/// Shift+Tab as Windows sends it: Shift held, then Tab.
fn shift_tab(ui: &Ui) {
    holding(ui, Key::Shift, || press(ui, Key::Tab));
}

fn type_keys(ui: &Ui, text: &str) {
    for c in text.chars() {
        press(ui, c.to_string());
    }
}

/// Clicks a field, selects what it holds and types `text` over it.
fn retype(ui: &Ui, label: &str, text: &str) {
    click(&field(ui, label));
    holding(ui, Key::Control, || press(ui, "a"));
    press(ui, Key::Backspace);
    type_keys(ui, text);
}

fn count(engine: &FixtureLocalAi, prefix: &str) -> usize {
    engine
        .calls()
        .iter()
        .filter(|c| c.starts_with(prefix))
        .count()
}

/// Waits for the engine to hear a call it hears on a thread of its own.
fn until(what: &str, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

const ADDRESS: &str = "Local AI server address";
const MODEL: &str = "Local AI model";
const PROMPT: &str = "Notes analysis prompt";
const INSTRUCTION: &str = "Transform instruction";
const BLOCKED: &str = "Not used while Use local AI is off.";

#[test]
fn the_local_ai_page_works_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
    let engine = Arc::new(FixtureLocalAi::new(None));
    main.use_local_ai(engine.clone());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    // Standard's size, so the whole page is in view.
    ui.window().set_size(slint::LogicalSize::new(1120.0, 760.0));
    assert!(main.local_ai().is_none(), "no page state before it opens");
    assert!(
        !main.local_ai_thread_running(),
        "no settings thread before the page first opens"
    );
    main.navigate(Page::LocalAi);
    pump(&main);
    assert!(main.local_ai().is_some());
    assert!(main.local_ai_thread_running());
    assert_eq!(ui.get_page_title(), "Local AI");
    assert!(engine.calls().contains(&"settings".to_string()));

    // ---- what the page shows on today's fixture ----
    for card in ["Local AI server", "What it powers", "Transform selection"] {
        assert!(
            with_role(&ui, card, AccessibleRole::Groupbox).is_some(),
            "the {card} card"
        );
    }
    assert_eq!(switch(&ui).accessible_checked(), Some(true));
    assert_eq!(value(&ui, ADDRESS), "http://127.0.0.1:1234/v1");
    assert_eq!(value(&ui, MODEL), "gemma-3-4b-it");
    assert!(value(&ui, PROMPT).starts_with("Summarize this dictated note"));
    assert_eq!(
        field(&ui, MODEL).accessible_placeholder_text().as_deref(),
        Some("Loaded model (automatic)")
    );
    let row = with_role(&ui, "Use local AI", AccessibleRole::Groupbox).unwrap();
    assert_eq!(
        row.accessible_description().as_deref(),
        Some("Turns on note analysis and transform selection.")
    );
    let transform_row = with_role(&ui, "Transform selection", AccessibleRole::Groupbox)
        .filter(|e| {
            e.accessible_description()
                .is_some_and(|d| d.starts_with("Rewrite"))
        })
        .or_else(|| {
            ElementHandle::find_by_accessible_label(&ui, "Transform selection").find(|e| {
                e.accessible_description()
                    .is_some_and(|d| d.starts_with("Rewrite"))
            })
        })
        .expect("the Transform selection feature row");
    assert_eq!(
        transform_row.accessible_description().as_deref(),
        Some("Rewrite highlighted text in any app with Ctrl + Alt + R.")
    );
    assert!(says(&ui, "Local AI server"), "nothing tested yet");
    assert!(!says(&ui, BLOCKED));

    // ---- More ----
    // The kit's `FlowText` lays its "More" out from measured text, which
    // the testing backend does not measure (its height is 0 here), so the
    // link is not built headless: its click is the callback it calls. The
    // golden pictures show it, and the Windows proof clicks it.
    let data = ui.global::<LocalAiData>();
    data.invoke_more(LocalAiMore::Enabled);
    pump(&main);
    assert_eq!(
        with_role(&ui, "Use local AI", AccessibleRole::Groupbox)
            .unwrap()
            .accessible_description()
            .as_deref(),
        Some("Turns on note analysis and transform selection. Text goes only to the server below.")
    );
    data.invoke_more(LocalAiMore::Address);
    pump(&main);
    assert_eq!(
        with_role(&ui, "Server address", AccessibleRole::Groupbox)
            .unwrap()
            .accessible_description()
            .as_deref(),
        Some(
            "LM Studio, Ollama or any OpenAI-compatible server. LM Studio uses http://127.0.0.1:1234/v1."
        )
    );

    // ---- the keyboard, in today's order ----
    // The switch: a click focuses and flips it, Space flips it back.
    click(&switch(&ui));
    pump(&main);
    assert!(
        engine
            .calls()
            .contains(&"patch notesAnalysisEnabled=false".to_string())
    );
    assert!(says(&ui, BLOCKED), "the stacked rows say why");
    assert!(
        with_role(&ui, INSTRUCTION, AccessibleRole::TextInput).is_none(),
        "no Transform selection card while off"
    );
    assert!(ElementHandle::find_by_accessible_label(&ui, "Off").count() >= 2);
    press(&ui, " ");
    pump(&main);
    assert_eq!(count(&engine, "patch notesAnalysisEnabled=true"), 1);
    assert!(!says(&ui, BLOCKED));
    // Tab: the address (its More is open, so no longer a stop).
    let saves_before = count(&engine, "patch");
    press(&ui, Key::Tab);
    press(&ui, Key::End);
    type_keys(&ui, "/");
    pump(&main);
    assert_eq!(value(&ui, ADDRESS), "http://127.0.0.1:1234/v1/");
    assert_eq!(
        count(&engine, "patch"),
        saves_before,
        "nothing is saved while typing"
    );
    // Tab: the model; leaving the address saved it.
    press(&ui, Key::Tab);
    pump(&main);
    assert!(
        engine.calls().contains(
            &"patch notesAnalysisEndpoint http://127.0.0.1:1234 (25 characters)".to_string()
        ),
        "{:?}",
        engine.calls()
    );
    // A field reached by Tab has its text selected, as in Chromium.
    press(&ui, Key::End);
    type_keys(&ui, "-q4");
    // Tab: the prompt; leaving the model saved it.
    press(&ui, Key::Tab);
    pump(&main);
    assert_eq!(engine.stored().model, "gemma-3-4b-it-q4");
    // Ctrl+End: the end of the text (End is the end of a wrapped line).
    holding(&ui, Key::Control, || press(&ui, Key::End));
    type_keys(&ui, " Be brief.");
    // Tab: Test connection, which Space presses; leaving the prompt saved it.
    press(&ui, Key::Tab);
    pump(&main);
    assert!(
        engine.stored().prompt.ends_with(" Be brief."),
        "{:?} / {:?}",
        engine.stored().prompt,
        value(&ui, PROMPT)
    );
    press(&ui, " ");
    pump(&main);
    until("the probe", || count(&engine, "status") == 1);
    pump(&main);
    assert!(says(&ui, "Connected"));
    assert!(says(&ui, "Available models (set to \"gemma-3-4b-it-q4\"):"));
    assert!(says(&ui, "gemma-3-4b-it") && says(&ui, "qwen2.5-7b-instruct"));
    // Tab: the instruction, then Ctrl+Enter runs it.
    press(&ui, Key::Tab);
    type_keys(&ui, "shorter");
    pump(&main);
    assert_eq!(value(&ui, INSTRUCTION), "shorter");
    holding(&ui, Key::Control, || press(&ui, Key::Return));
    pump(&main);
    until("the transform", || count(&engine, "transform") == 1);
    assert_eq!(
        value(&ui, INSTRUCTION),
        "shorter",
        "Ctrl+Enter adds no line"
    );
    // Tab: the Transform selection button, which Enter presses.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    until("the second transform", || count(&engine, "transform") == 2);
    // Shift+Tab twice: back over the instruction to Test connection.
    shift_tab(&ui);
    shift_tab(&ui);
    engine.set_server(Server::Down);
    press(&ui, Key::Return);
    pump(&main);
    until("the second probe", || count(&engine, "status") == 2);
    pump(&main);
    assert!(says(&ui, "Not running"));
    assert!(says(&ui, "No local AI server answered at"));
    assert!(says(&ui, "http://127.0.0.1:1234/v1"));
    assert!(says(&ui, &format!("). {DOWN_ERROR}")));

    // ---- the mouse ----
    engine.set_server(Server::NoModels);
    click(&button(&ui, "Test connection"));
    pump(&main);
    until("the third probe", || count(&engine, "status") == 3);
    pump(&main);
    assert!(says(
        &ui,
        "The server answered but has no model loaded. Load one, for example in LM Studio, so Scribe has something to run."
    ));
    engine.fail_transform(
        "No text was selected. Highlight some text in the other app first, then transform it.",
    );
    click(&button(&ui, "Transform selection"));
    pump(&main);
    until("the third transform", || count(&engine, "transform") == 3);
    pump(&main);
    let refused =
        "No text was selected. Highlight some text in the other app first, then transform it.";
    assert!(says(&ui, refused));
    // Read out when it appears, as today's `role="alert"`.
    assert_eq!(
        ElementHandle::find_by_accessible_label(&ui, refused)
            .find(|e| e.accessible_role() == Some(AccessibleRole::Text))
            .and_then(|e| e.accessible_live_region()),
        Some(AccessibleLiveness::Assertive)
    );
    // A slow server: the button says so and waits; the window answers.
    engine.hold();
    click(&button(&ui, "Test connection"));
    pump_saves(&main);
    let checking = button(&ui, "Checking...");
    assert_eq!(checking.accessible_enabled(), Some(false));
    click(&checking);
    // A save goes through while the server is slow.
    retype(&ui, MODEL, "slow-day");
    press(&ui, Key::Tab);
    pump_saves(&main);
    assert_eq!(engine.stored().model, "slow-day");
    engine.release();
    pump(&main);
    until("the fourth probe", || count(&engine, "status") == 4);
    assert_eq!(
        count(&engine, "status"),
        4,
        "a click while checking asks nothing"
    );

    // ---- a refused save: the old value back, today's words, Refresh ----
    retype(&ui, ADDRESS, "localhost:1234");
    click(&field(&ui, MODEL));
    pump(&main);
    assert_eq!(value(&ui, ADDRESS), "http://127.0.0.1:1234/v1/");
    let refusal = "notesAnalysisEndpoint must be an http(s) URL when notes analysis is enabled.";
    assert!(says(&ui, refusal));
    let reads = count(&engine, "settings");
    click(&button(&ui, "Refresh"));
    pump(&main);
    assert_eq!(count(&engine, "settings"), reads + 1);

    // ---- a server that is not this PC: said once saved, never refused ----
    let sent = "This server is not on this PC. Notes and selected text will be sent to it.";
    let plain = "This server is not on this PC. Notes and selected text will be sent to it, \
                 and an http address sends them without encryption.";
    assert!(
        !says(&ui, sent) && !says(&ui, plain),
        "this PC needs no word"
    );
    for (address, words) in [
        ("http://192.168.1.20:1234/v1", Some(plain)),
        ("https://ai.example.com/v1", Some(sent)),
        ("http://localhost.example.com/v1", Some(plain)),
        ("http://127.1:1234/v1", None),
        ("http://localhost:1234/v1", None),
    ] {
        retype(&ui, ADDRESS, address);
        click(&field(&ui, MODEL));
        pump(&main);
        assert_eq!(engine.stored().endpoint, address, "it is saved");
        for text in [sent, plain] {
            assert_eq!(says(&ui, text), words == Some(text), "{address}");
        }
        if let Some(text) = words {
            let line = ElementHandle::find_by_accessible_label(&ui, text)
                .next()
                .unwrap();
            assert_eq!(
                line.accessible_live_region(),
                Some(AccessibleLiveness::Polite)
            );
        }
    }

    // ---- leaving: the typed field is saved, the instruction goes ----
    retype(&ui, MODEL, "llama3");
    pump(&main);
    main.navigate(Page::Home);
    pump(&main);
    assert!(main.local_ai().is_none());
    until("the save on close", || engine.stored().model == "llama3");
    assert!(with_role(&ui, ADDRESS, AccessibleRole::TextInput).is_none());
    main.navigate(Page::LocalAi);
    pump(&main);
    assert_eq!(value(&ui, MODEL), "llama3");
    assert_eq!(
        value(&ui, INSTRUCTION),
        "",
        "the instruction went with the page"
    );
    assert!(says(&ui, "Local AI server"), "the last test went too");
    main.close();
    pump(&main);
    assert!(!main.is_open());
    assert!(main.local_ai().is_none());
    // With the page gone and nothing queued, its settings thread ends.
    until("the settings thread to end", || {
        !main.local_ai_thread_running()
    });
}
