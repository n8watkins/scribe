//! The Transcribe a file page in the main window on Slint's headless
//! platform, on the fixture engine: a path typed by keys, Transcribe by
//! mouse and by Enter, the page while one runs (the field and the button
//! wait, a second start does nothing), the transcription going on after the
//! page and the window close and its text there when they open again, the
//! error line in the engine's words, Copy and Save by keyboard and by mouse
//! ("Copied", "Saved to ..."), the Tab order, and nothing of it in the
//! history. One test, so the testing backend is set up once.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_native::{
    nav::Page,
    pages::transcribe::fixtures::{FixtureTranscribe, PATH, TEXT},
    state::ShellState,
    ui::TranscribeData,
    window::MainWindow,
};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
type Ui = scribe_native::ui::ScribeWindow;

const WAIT: Duration = Duration::from_secs(10);

/// Lets the page's calls answer (unless the engine holds them), then runs
/// what they queued for the interface thread, as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..3 {
        if let Some(page) = main.transcribe()
            && !page.model().busy
        {
            assert!(page.wait_idle(WAIT), "the page's calls answer");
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

/// Waits (with a deadline) until the running transcription has answered.
fn finish(main: &MainWindow) {
    let page = main.transcribe().expect("the page's state");
    assert!(page.wait_idle(WAIT), "the transcription answers");
    pump(main);
}

fn with_role(ui: &Ui, label: &str, role: AccessibleRole) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label).find(|e| e.accessible_role() == Some(role))
}

fn button(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Button).unwrap_or_else(|| panic!("the {label} button"))
}

fn field(ui: &Ui) -> ElementHandle {
    with_role(ui, "Audio or video file path", AccessibleRole::TextInput).expect("the path field")
}

fn result(ui: &Ui) -> Option<ElementHandle> {
    with_role(ui, "File transcription result", AccessibleRole::TextInput)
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

fn shift_tab(ui: &Ui) {
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    press(ui, Key::Tab);
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
}

fn typed(ui: &Ui, text: &str) {
    for c in text.chars() {
        press(ui, c.to_string());
    }
}

#[test]
fn the_transcribe_page_works_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
    let engine = Arc::new(FixtureTranscribe::new(None));
    main.use_transcribe(engine.clone());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    ui.window().set_size(slint::LogicalSize::new(1120.0, 760.0));
    assert!(main.transcribe().is_none(), "no page state before it opens");
    main.navigate(Page::TranscribeFile);
    pump(&main);
    assert!(main.transcribe().is_some());
    assert_eq!(ui.get_page_title(), "Transcribe a file");
    assert!(with_role(&ui, "Transcribe a file", AccessibleRole::Groupbox).is_some());
    assert_eq!(
        field(&ui).accessible_placeholder_text().as_deref(),
        Some(PATH)
    );

    // ---- Transcribe waits for a path ----
    assert_eq!(button(&ui, "Transcribe").accessible_enabled(), Some(false));
    assert!(result(&ui).is_none());
    // Enter in the empty field asks nothing.
    field(&ui).mock_single_click(PointerEventButton::Left);
    press(&ui, Key::Return);
    pump(&main);
    assert!(engine.calls().is_empty(), "{:?}", engine.calls());

    // ---- a path typed, Transcribe by mouse; the page while it runs ----
    typed(&ui, PATH);
    pump(&main);
    assert_eq!(field(&ui).accessible_value().as_deref(), Some(PATH));
    assert_eq!(button(&ui, "Transcribe").accessible_enabled(), Some(true));
    engine.hold();
    button(&ui, "Transcribe").mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert_eq!(engine.calls(), vec![format!("transcribe {PATH}")]);
    let running = button(&ui, "Transcribing...");
    assert_eq!(running.accessible_enabled(), Some(false));
    assert_eq!(field(&ui).accessible_enabled(), Some(false));
    assert!(ui.global::<TranscribeData>().get_busy());
    // A second start (what Enter in the field sends) while one runs.
    ui.global::<TranscribeData>().invoke_start();
    pump(&main);
    assert_eq!(engine.calls().len(), 1, "one transcription at a time");

    // ---- it goes on when the page and the window close ----
    main.navigate(Page::Home);
    pump(&main);
    assert!(with_role(&ui, "Transcribing...", AccessibleRole::Button).is_none());
    main.navigate(Page::TranscribeFile);
    pump(&main);
    assert_eq!(
        button(&ui, "Transcribing...").accessible_enabled(),
        Some(false),
        "still running when the page opens again"
    );
    assert_eq!(field(&ui).accessible_value().as_deref(), Some(PATH));
    main.close();
    pump(&main);
    assert!(!main.is_open());
    engine.release();
    finish(&main);
    main.open(None).unwrap();
    let ui = main.window().unwrap();
    pump(&main);
    assert_eq!(main.page(), Page::TranscribeFile);
    let text = result(&ui).expect("the result is there after the window opens again");
    assert_eq!(text.accessible_value().as_deref(), Some(TEXT));
    assert_eq!(text.accessible_read_only(), Some(true));
    assert!(says(&ui, "Done in 3.2 s"));
    assert_eq!(button(&ui, "Transcribe").accessible_enabled(), Some(true));

    // ---- the Tab order (field, Transcribe, result, Copy, Save), and Copy
    // and Save by keyboard: a stop out of order would start a
    // transcription or type into the field instead ----
    let copies = |e: &FixtureTranscribe| e.calls().iter().filter(|c| c.starts_with("copy")).count();
    field(&ui).mock_single_click(PointerEventButton::Left);
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, " ");
    pump(&main);
    assert_eq!(copies(&engine), 1, "{:?}", engine.calls());
    assert_eq!(engine.calls().len(), 2, "{:?}", engine.calls());
    assert!(with_role(&ui, "Copied", AccessibleRole::Button).is_some());
    assert_eq!(field(&ui).accessible_value().as_deref(), Some(PATH));
    // Shift+Tab as Windows sends it: back to Copy from Save.
    press(&ui, Key::Tab);
    shift_tab(&ui);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(copies(&engine), 2, "{:?}", engine.calls());
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(
        engine
            .calls()
            .iter()
            .any(|c| c.starts_with(&format!("save {PATH} ")))
    );
    assert_eq!(
        ui.global::<TranscribeData>().get_saved_path().as_str(),
        format!("{PATH}.txt")
    );

    // ---- Copy and Save by mouse ----
    let calls = engine.calls().len();
    button(&ui, "Copied").mock_single_click(PointerEventButton::Left);
    button(&ui, "Save as .txt next to the file").mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert_eq!(engine.calls().len(), calls + 2, "{:?}", engine.calls());

    // ---- a refused save says why ----
    engine.fail_next("save_text_failed", "Could not write the text file.");
    button(&ui, "Save as .txt next to the file").mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert!(says(&ui, "Could not write the text file."));
    assert!(result(&ui).is_some(), "the result stays");

    // ---- Enter in the field starts the next; a failure is the engine's words ----
    let missing = "No file found at C:\\Users\\you\\missing.wav. Check the path and try again.";
    engine.fail_next("file_not_found", missing);
    field(&ui).set_accessible_value("C:\\Users\\you\\missing.wav");
    field(&ui).mock_single_click(PointerEventButton::Left);
    press(&ui, Key::Return);
    finish(&main);
    assert!(
        engine
            .calls()
            .contains(&"transcribe C:\\Users\\you\\missing.wav".to_string())
    );
    assert!(says(&ui, missing));
    assert!(!says(&ui, "Could not write the text file."));
    assert!(result(&ui).is_none(), "the last result went");
    assert!(!says(&ui, "Done in 3.2 s"));

    // ---- a friendly sentence where today's has one ----
    engine.fail_next("whisper_transcription_failed", "whisper-cli exited with 3");
    button(&ui, "Transcribe").mock_single_click(PointerEventButton::Left);
    finish(&main);
    assert!(says(
        &ui,
        "Whisper transcription failed. Try again or choose another model."
    ));

    // ---- nothing but the file commands reach the engine (no history) ----
    assert!(
        engine.calls().iter().all(|c| c.starts_with("transcribe ")
            || c.starts_with("copy ")
            || c.starts_with("save ")),
        "{:?}",
        engine.calls()
    );
}
