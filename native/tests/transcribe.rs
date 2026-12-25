//! The Transcribe a file page in the main window on Slint's headless
//! platform, on the fixture engine: a path typed by keys, Transcribe by
//! mouse and by Enter, the page while one runs (the field and the button
//! wait, a second start does nothing), the transcription going on after the
//! page and the window close and its text there when they open again, the
//! error line in the engine's words, Copy and Save by keyboard and by mouse
//! ("Copied", "Saved to ..."), the Tab order, the focus after Enter and
//! after a slow save, a held Space or Enter, and what the engine heard, in
//! order (the real engine's own test, `transcribe_engine.rs`, shows nothing
//! reaches the history). Every line is asserted through what a screen
//! reader is told. Then Browse by mouse and by keyboard, and files dragged
//! over the window as Windows says it: the sign, the drop that fills the
//! field, the drops refused, and the ones no open page may take. One test,
//! so the testing backend is set up once.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleLiveness, AccessibleRole, ElementHandle};
use scribe_native::{
    nav::Page,
    pages::transcribe::{
        FileDrag,
        fixtures::{FixtureTranscribe, PATH, TEXT},
    },
    state::ShellState,
    ui::TranscribeData,
    window::MainWindow,
};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
type Ui = scribe_native::ui::ScribeWindow;

const WAIT: Duration = Duration::from_secs(10);
const BUSY: &str = "Transcribing. Large files can take a while.";
const DROP_HINT: &str = "You can also drop a file anywhere on this page.";
const DROP_HERE: &str = "Drop the file here. Then press Transcribe to turn it into text.";

/// Lets the page's calls answer (unless the engine holds them), then runs
/// what they queued for the interface thread, as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..3 {
        if let Some(page) = main.transcribe()
            && !page.model().busy
            && !page.model().saving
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

/// Waits (with a deadline) until the engine has heard `count` calls: a held
/// call records itself on its own thread, which nothing else waits for.
fn heard(engine: &FixtureTranscribe, count: usize) {
    let deadline = std::time::Instant::now() + WAIT;
    while engine.calls().len() < count {
        assert!(
            std::time::Instant::now() < deadline,
            "the engine heard {:?}, not {count} calls",
            engine.calls()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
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

/// A key held down: its press, `repeats` auto-repeats, and its release.
fn held(ui: &Ui, text: impl Into<slint::SharedString>, repeats: usize) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    for _ in 0..repeats {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressRepeated { text: text.clone() });
    }
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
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
    // The held call is on its own thread and `pump` does not wait while
    // one runs: wait until the engine has it.
    heard(&engine, 1);
    assert_eq!(engine.calls(), vec!["transcribe fixture path"]);
    let running = button(&ui, "Transcribing...");
    assert_eq!(running.accessible_enabled(), Some(false));
    assert_eq!(field(&ui).accessible_enabled(), Some(false));
    assert_eq!(button(&ui, "Browse").accessible_enabled(), Some(false));
    assert!(says(&ui, BUSY));
    assert!(!says(&ui, DROP_HINT));
    // A file dropped now is refused, and the running one's path stays.
    main.file_drag(FileDrag::Over("other.mp3".into()));
    pump(&main);
    assert!(says(
        &ui,
        "Scribe is still transcribing a file. Drop the next one when it is done."
    ));
    main.file_drag(FileDrag::Dropped("other.mp3".into()));
    pump(&main);
    assert_eq!(field(&ui).accessible_value().as_deref(), Some(PATH));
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
    assert!(!says(&ui, BUSY));
    assert_eq!(button(&ui, "Transcribe").accessible_enabled(), Some(true));

    // ---- the Tab order (field, Browse, Transcribe, result, Copy, Save),
    // and Copy and Save by keyboard: a stop out of order would open the
    // dialog, start a transcription or type into the field instead ----
    let copies = |e: &FixtureTranscribe| e.calls().iter().filter(|c| c.starts_with("copy")).count();
    field(&ui).mock_single_click(PointerEventButton::Left);
    press(&ui, Key::Tab);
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
    // ---- a held Space or Enter on Copy copies once ----
    held(&ui, " ", 3);
    pump(&main);
    assert_eq!(copies(&engine), 3, "{:?}", engine.calls());
    held(&ui, Key::Return, 3);
    pump(&main);
    assert_eq!(copies(&engine), 4, "{:?}", engine.calls());

    // ---- a slow Save by keyboard: the focus stays on it ----
    let saved = format!("Saved to {PATH}.txt");
    assert!(!says(&ui, &saved));
    engine.hold();
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    let saving = button(&ui, "Saving...");
    assert_eq!(saving.accessible_enabled(), Some(false));
    engine.release();
    finish(&main);
    assert!(says(&ui, &saved));
    let saves = |e: &FixtureTranscribe| e.calls().iter().filter(|c| c.starts_with("save")).count();
    assert_eq!(saves(&engine), 1, "{:?}", engine.calls());
    // Enter again is on Save still, not lost and not in the field. An
    // unheld save is waited for with `finish`: `pump` does not wait while
    // a save runs (a held one would never answer), so under load it could
    // read the page before the answer came.
    press(&ui, Key::Return);
    finish(&main);
    assert_eq!(saves(&engine), 2, "{:?}", engine.calls());
    assert_eq!(field(&ui).accessible_value().as_deref(), Some(PATH));

    // ---- Copy and Save by mouse ----
    let calls = engine.calls().len();
    button(&ui, "Copied").mock_single_click(PointerEventButton::Left);
    finish(&main);
    button(&ui, "Save as .txt next to the file").mock_single_click(PointerEventButton::Left);
    finish(&main);
    assert_eq!(engine.calls().len(), calls + 2, "{:?}", engine.calls());

    // ---- a refused save says why ----
    engine.fail_next("save_text_failed", "Could not write the text file.");
    button(&ui, "Save as .txt next to the file").mock_single_click(PointerEventButton::Left);
    finish(&main);
    assert!(says(&ui, "Could not write the text file."));
    assert!(result(&ui).is_some(), "the result stays");

    // ---- Enter in the field starts the next; a failure is the engine's words ----
    let missing = "No file found at C:\\Users\\you\\missing.wav. Check the path and try again.";
    engine.fail_next("file_not_found", missing);
    field(&ui).set_accessible_value("C:\\Users\\you\\missing.wav");
    field(&ui).mock_single_click(PointerEventButton::Left);
    press(&ui, Key::Return);
    finish(&main);
    assert_eq!(
        engine.calls().last().map(String::as_str),
        Some("transcribe other path")
    );
    assert!(says(&ui, missing));
    // The error line is read out as it appears, at once (a live region).
    assert!(
        ElementHandle::find_by_accessible_label(&ui, missing)
            .any(|e| e.accessible_live_region() == Some(AccessibleLiveness::Assertive)),
        "the error line is an assertive live region"
    );
    assert!(
        !says(&ui, &saved),
        "the last save's line went with its result"
    );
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

    // ---- the focus after Enter in the field: it stays in the field, which
    // waits while the transcription runs and takes keys again after ----
    engine.hold();
    field(&ui).set_accessible_value(PATH);
    field(&ui).mock_single_click(PointerEventButton::Left);
    press(&ui, Key::End);
    press(&ui, Key::Return);
    pump(&main);
    assert!(says(&ui, BUSY));
    typed(&ui, "x");
    pump(&main);
    assert_eq!(
        field(&ui).accessible_value().as_deref(),
        Some(PATH),
        "the field waits"
    );
    engine.release();
    finish(&main);
    typed(&ui, "x");
    pump(&main);
    assert_eq!(
        field(&ui).accessible_value().as_deref(),
        Some(format!("{PATH}x").as_str()),
        "the field has the focus again"
    );

    // ---- what the engine heard, in order: nothing but the page's commands,
    // no path and no text ----
    let characters = TEXT.chars().count();
    let copy = format!("copy {characters} characters");
    let save = format!("save fixture path, {characters} characters");
    assert_eq!(
        engine.calls(),
        vec![
            "transcribe fixture path".to_string(),
            copy.clone(),
            copy.clone(),
            copy.clone(),
            copy.clone(),
            save.clone(),
            save.clone(),
            copy.clone(),
            save.clone(),
            save.clone(),
            "transcribe other path".to_string(),
            "transcribe other path".to_string(),
            "transcribe fixture path".to_string(),
        ]
    );

    // ---- Browse by mouse: the file goes in the field, nothing starts ----
    let calls = engine.calls().len();
    let shown = |text: &str| {
        assert_eq!(field(&ui).accessible_value().as_deref(), Some(text));
    };
    button(&ui, "Browse").mock_single_click(PointerEventButton::Left);
    pump(&main);
    shown(PATH);
    assert_eq!(engine.calls().len(), calls + 1, "{:?}", engine.calls());
    // By keyboard: one Tab from the field; Browse keeps the focus after,
    // and Transcribe is the next stop.
    let folder = tempfile::tempdir().unwrap();
    let picked = folder.path().join("picked.m4a");
    engine.pick(Some(&picked));
    field(&ui).mock_single_click(PointerEventButton::Left);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    shown(&picked.to_string_lossy());
    // Closed with no file, the field keeps what it has.
    engine.pick(None);
    press(&ui, " ");
    pump(&main);
    shown(&picked.to_string_lossy());
    assert_eq!(
        engine.calls().last().map(String::as_str),
        Some("browse from the last folder")
    );
    assert_eq!(engine.calls().len(), calls + 3, "{:?}", engine.calls());
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    finish(&main);
    assert_eq!(
        engine.calls().last().map(String::as_str),
        Some("transcribe other path")
    );
    let calls = engine.calls().len();

    // ---- a file dragged in: the sign is read out, and goes when it leaves ----
    let clip = folder.path().join("dropped.MP3");
    std::fs::write(&clip, b"not read").unwrap();
    assert!(says(&ui, DROP_HINT));
    main.file_drag(FileDrag::Over(clip.clone()));
    pump(&main);
    assert!(
        ElementHandle::find_by_accessible_label(&ui, DROP_HERE)
            .any(|e| e.accessible_live_region() == Some(AccessibleLiveness::Polite)),
        "the sign is a polite live region"
    );
    main.file_drag(FileDrag::Left);
    pump(&main);
    assert!(!says(&ui, DROP_HERE));
    // Let go: it is in the field, and the last result stays.
    main.file_drag(FileDrag::Over(clip.clone()));
    main.file_drag(FileDrag::Dropped(clip.clone()));
    pump(&main);
    assert!(!says(&ui, DROP_HERE));
    shown(&clip.to_string_lossy());
    assert!(result(&ui).is_some());

    // ---- several files at once: one line says why, read out at once ----
    let one = "Scribe transcribes one file at a time. Drop just one.";
    for file in ["a.mp3", "b.mp3"] {
        main.file_drag(FileDrag::Over(file.into()));
    }
    pump(&main);
    assert!(says(
        &ui,
        "One file at a time. Drop just one audio or video file."
    ));
    for file in ["a.mp3", "b.mp3"] {
        main.file_drag(FileDrag::Dropped(file.into()));
    }
    pump(&main);
    assert!(
        ElementHandle::find_by_accessible_label(&ui, one)
            .any(|e| e.accessible_live_region() == Some(AccessibleLiveness::Assertive)),
        "the refusal is an assertive live region"
    );
    shown(&clip.to_string_lossy());

    // ---- a drag on another page, or under a dialog, is not the page's ----
    let ignored = |why: &str| {
        main.file_drag(FileDrag::Over(PATH.into()));
        pump(&main);
        assert!(!says(&ui, DROP_HERE), "{why}");
        main.file_drag(FileDrag::Dropped(PATH.into()));
        pump(&main);
    };
    ui.set_dialog_open(true);
    ignored("a dialog is open");
    ui.set_dialog_open(false);
    main.navigate(Page::Home);
    pump(&main);
    ignored("Home is open");
    main.navigate(Page::TranscribeFile);
    pump(&main);
    shown(&clip.to_string_lossy());

    // ---- nor is one that came in over the page and is let go elsewhere ----
    let other = folder.path().join("other.mp3");
    std::fs::write(&other, b"not read").unwrap();
    let let_go = |why: &str| {
        main.file_drag(FileDrag::Dropped(other.clone()));
        pump(&main);
        main.navigate(Page::TranscribeFile);
        ui.set_dialog_open(false);
        pump(&main);
        assert!(!says(&ui, DROP_HERE), "{why}");
        assert_eq!(
            field(&ui).accessible_value().as_deref(),
            Some(&*clip.to_string_lossy()),
            "{why}"
        );
    };
    main.file_drag(FileDrag::Over(other.clone()));
    main.navigate(Page::Home);
    let_go("Home opened during the drag");
    main.file_drag(FileDrag::Over(other.clone()));
    ui.set_dialog_open(true);
    let_go("a dialog opened during the drag");
    // One that ended without a word, then one that came in under a dialog.
    main.file_drag(FileDrag::Over(other.clone()));
    main.file_drag(FileDrag::MouseMoved);
    ui.set_dialog_open(true);
    main.file_drag(FileDrag::Over(other.clone()));
    ui.set_dialog_open(false);
    let_go("the drag came in under a dialog");
    assert_eq!(engine.calls().len(), calls, "{:?}", engine.calls());
}
