//! The Models and language page in the main window on Slint's headless
//! platform, on the fixture engine (which announces downloads and saves
//! through the shell's state, as the real engine's host does): the cards
//! and today's words, the keyboard's order through the top of the page, the
//! catalog opened by keyboard, a download with its progress and Cancel, a
//! download that goes on after the page closes, a failed download and
//! Retry, choosing a model, deleting one after the dialog in today's words
//! (Escape keeps it), the language and GPU lists, a refused save rolled
//! back with today's error line, and the page's state going with the page.
//! One test, so the testing backend is set up once.

use std::sync::Arc;
use std::time::{Duration, Instant};

use i_slint_backend_testing::{AccessibleLiveness, AccessibleRole, ElementHandle};
use scribe_core::{events::CoreEvent, model_manager::ModelDownloadProgress, models::ModelStatus};
use scribe_native::{
    nav::Page, pages::models::fixtures::FixtureModels, state::ShellState, window::MainWindow,
};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
type Ui = scribe_native::ui::ScribeWindow;

/// Lets the page's job thread finish, then runs what it queued for the
/// interface thread, as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..4 {
        if let Some(page) = main.models() {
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

/// Pumps until `done` holds: a download and a delete run on threads of
/// their own, outside the page's job thread.
fn pump_until(main: &MainWindow, what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        pump(main);
        if done() {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::yield_now();
    }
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

/// A model's row in the catalog.
fn row(ui: &Ui, name: &str) -> Option<ElementHandle> {
    with_role(ui, name, AccessibleRole::ListItem)
}

/// A control in `name`'s row.
fn in_row(ui: &Ui, name: &str, label: &str, role: AccessibleRole) -> Option<ElementHandle> {
    row(ui, name)?
        .query_descendants()
        .match_accessible_label(label)
        .match_accessible_role(role)
        .find_first()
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

fn count(engine: &FixtureModels, call: &str) -> usize {
    engine.calls().iter().filter(|c| *c == call).count()
}

#[test]
fn the_models_page_works_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let state = Arc::new(ShellState::new());
    let main = MainWindow::new(true, state.clone(), None);
    let announce = state.clone();
    let engine = Arc::new(FixtureModels::new(None).with_emit(move |e| announce.apply(e)));
    main.use_models(engine.clone());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    assert!(
        main.models().is_none(),
        "no page state before the page opens"
    );
    main.navigate(Page::ModelsLanguage);
    pump_until(&main, "the probe", || {
        engine.calls().contains(&"probe".to_string())
            && says(
                &ui,
                "Detected: AMD Radeon RX 7800 XT, AMD Radeon(TM) Graphics",
            )
    });
    assert_eq!(ui.get_page_title(), "Models & language");

    // ---- the cards, in today's words ----
    for card in ["Models", "Browse models", "Language", "GPU acceleration"] {
        assert!(
            ElementHandle::find_by_accessible_label(&ui, card)
                .next()
                .is_some(),
            "the {card} card"
        );
    }
    assert!(says(&ui, "Small English Q5_1"), "the active model");
    assert!(says(&ui, "541 MiB"));
    assert!(says(&ui, "3 models downloaded"));
    let catalog = with_role(&ui, "Browse models", AccessibleRole::Button).expect("the toggle");
    assert_eq!(
        catalog.accessible_description().as_deref(),
        Some("3 of 11 downloaded")
    );
    assert_eq!(catalog.accessible_expanded(), Some(false));
    assert!(
        row(&ui, "Tiny English").is_none(),
        "the catalog starts closed"
    );

    // ---- the keyboard through the top of the page, in today's order ----
    button(&ui, "Open models folder").mock_single_click(PointerEventButton::Left);
    // (Opening the folder runs on a thread of its own, which `pump` does
    // not wait for.)
    let opened = |times| count(&engine, "open-folder") == times;
    pump_until(&main, "the folder", || opened(1));
    // Shift+Tab: Refresh; Space reads the list again.
    let reads = count(&engine, "models");
    shift_tab(&ui);
    press(&ui, " ");
    pump(&main);
    assert_eq!(count(&engine, "models"), reads + 1, "Refresh by keyboard");
    // Tab: Open models folder.
    press(&ui, Key::Tab);
    press(&ui, " ");
    pump_until(&main, "Tab to reach Open models folder", || opened(2));
    // Tab: the keep-loaded row's More, then its switch.
    let more_shown = || {
        ElementHandle::find_by_accessible_label(&ui, "Keep the speech model loaded")
            .filter_map(|e| e.accessible_description())
            .any(|d| d.contains("Windows also sets aside 1.2 GB for it"))
    };
    assert!(!more_shown(), "the rest waits behind More");
    // (The link itself is not looked up by name here: its caveat arrives
    // after the page opened, and the headless search, which never draws,
    // still sees the link's `if` as it was then. Tab and Return walk the
    // live tree; the rows below check the name.)
    // Tab: the row's More; Return opens it, the link goes, and the focus
    // moves on to the row's switch; Space turns it off and on.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(more_shown(), "Tab reaches the row's More");
    press(&ui, " ");
    pump(&main);
    assert!(
        !engine.stored().keep_whisper_loaded,
        "after More, the focus is on the switch"
    );
    press(&ui, " ");
    pump(&main);
    assert!(engine.stored().keep_whisper_loaded, "the switch again");
    // Unload the model after now shows (the model is no longer kept
    // loaded once the engine says so); Tab past it reaches the catalog.
    // Tab: the catalog's toggle; Space opens it.
    let unload = with_role(&ui, "Unload the model after", AccessibleRole::Combobox).is_some();
    press(&ui, Key::Tab);
    if unload {
        press(&ui, Key::Tab);
    }
    press(&ui, " ");
    pump(&main);
    assert_eq!(
        with_role(&ui, "Browse models", AccessibleRole::Button)
            .unwrap()
            .accessible_expanded(),
        Some(true),
        "the catalog opens by keyboard"
    );
    assert!(says(
        &ui,
        "Downloads go to Scribe's models folder on this computer and work offline after that."
    ));
    assert!(row(&ui, "Tiny English").is_some());

    // ---- a download: progress, Cancel stops it, no model is offered ----
    engine.hold("download tiny.en");
    in_row(&ui, "Tiny English", "Download", AccessibleRole::Button)
        .expect("Download")
        .invoke_accessible_default_action();
    pump_until(&main, "the progress", || {
        in_row(
            &ui,
            "Tiny English",
            "Downloading Tiny English",
            AccessibleRole::ProgressIndicator,
        )
        .is_some()
    });
    let radio = in_row(
        &ui,
        "Tiny English",
        "Use Tiny English",
        AccessibleRole::RadioButton,
    )
    .expect("the radio");
    assert_eq!(
        radio.accessible_enabled(),
        Some(false),
        "never offered half-downloaded"
    );
    let cancel = in_row(&ui, "Tiny English", "Cancel", AccessibleRole::Button).expect("Cancel");
    assert_eq!(
        cancel.accessible_enabled(),
        Some(true),
        "Cancel works at once"
    );
    // The keyboard on Cancel, then the download moves on: the focus stays
    // on Cancel through its progress, and Space cancels. From the Show
    // list, Tab passes the three downloaded rows first (Small English Q5_1's
    // Delete, as its radio is the chosen one; Base English's and Large v3
    // Turbo's radio and Delete), then Tiny English's Cancel (its radio waits
    // while it downloads).
    with_role(&ui, "Show", AccessibleRole::Combobox)
        .unwrap()
        .mock_single_click(PointerEventButton::Left);
    press(&ui, Key::Escape);
    for _ in 0..6 {
        press(&ui, Key::Tab);
    }
    for percent in [20.0, 40.0, 60.0] {
        state.apply(&CoreEvent::ModelDownloadProgress(ModelDownloadProgress {
            model_id: "tiny.en".into(),
            bytes_downloaded: (percent * 1000.0) as u64,
            total_bytes: Some(100_000),
            percent: Some(percent),
            status: ModelStatus::Downloading,
        }));
        pump(&main);
    }
    assert_eq!(count(&engine, "cancel tiny.en"), 0);
    press(&ui, " ");
    pump_until(&main, "the cancel", || {
        engine.calls().contains(&"cancel tiny.en".to_string())
    });
    engine.release("download tiny.en");
    pump_until(&main, "the row back", || {
        in_row(&ui, "Tiny English", "Download", AccessibleRole::Button).is_some()
    });
    assert_eq!(
        engine.status_of("tiny.en"),
        Some(ModelStatus::NotDownloaded)
    );
    assert!(
        !says(&ui, "Download for Tiny English was cancelled."),
        "the user's own Cancel is no error"
    );

    // ---- a download that goes on after the page closes ----
    engine.hold("download tiny.en");
    in_row(&ui, "Tiny English", "Download", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump_until(&main, "the download", || engine.is_downloading("tiny.en"));
    main.navigate(Page::Home);
    pump(&main);
    assert!(main.models().is_none());
    // The closed page keeps none of what it showed (its rows and lists).
    {
        use slint::Model;
        let data = ui.global::<scribe_native::ui::ModelsData>();
        assert_eq!(data.get_rows().row_count(), 0, "the rows are let go");
        assert_eq!(data.get_language_options().row_count(), 0);
        assert_eq!(data.get_gpu_devices().row_count(), 0);
        assert!(!data.get_catalog_open());
    }
    engine.release("download tiny.en");
    pump_until(&main, "the end", || {
        engine.status_of("tiny.en") == Some(ModelStatus::Downloaded)
    });
    main.navigate(Page::ModelsLanguage);
    pump(&main);
    assert!(says(&ui, "4 models downloaded"));

    // ---- a failed download says why; Retry ----
    // A new page starts with the catalog closed again (today's state is
    // the view's own).
    with_role(&ui, "Browse models", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    // The catalog's box shows 320 px: Base (Multilingual) is below it
    // (the search sees only what is in view).
    assert!(row(&ui, "Base (Multilingual)").is_none());
    // The Show list by keyboard: Multilingual brings it up.
    let show = with_role(&ui, "Show", AccessibleRole::Combobox).expect("Show");
    assert_eq!(show.accessible_value().as_deref(), Some("All models"));
    show.mock_single_click(PointerEventButton::Left);
    press(&ui, Key::Escape);
    press(&ui, Key::DownArrow);
    press(&ui, Key::DownArrow);
    pump(&main);
    assert_eq!(
        with_role(&ui, "Show", AccessibleRole::Combobox)
            .unwrap()
            .accessible_value()
            .as_deref(),
        Some("Multilingual")
    );
    assert!(
        row(&ui, "Tiny English").is_none(),
        "English-only rows hidden"
    );
    engine.fail_download("base");
    in_row(
        &ui,
        "Base (Multilingual)",
        "Download",
        AccessibleRole::Button,
    )
    .expect("Download")
    .invoke_accessible_default_action();
    pump_until(&main, "the failure", || {
        in_row(&ui, "Base (Multilingual)", "Retry", AccessibleRole::Button).is_some()
    });
    assert!(says(
        &ui,
        "The downloaded model failed verification. Delete it and retry the download."
    ));
    in_row(&ui, "Base (Multilingual)", "Retry", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump_until(&main, "the retry", || {
        engine.status_of("base") == Some(ModelStatus::Downloaded)
    });

    // ---- choosing a model ----
    let show = with_role(&ui, "Show", AccessibleRole::Combobox).unwrap();
    show.mock_single_click(PointerEventButton::Left);
    press(&ui, Key::Escape);
    press(&ui, Key::UpArrow);
    press(&ui, Key::UpArrow);
    pump(&main);
    in_row(
        &ui,
        "Base English",
        "Use Base English",
        AccessibleRole::RadioButton,
    )
    .unwrap()
    .invoke_accessible_default_action();
    pump_until(&main, "the selection", || {
        engine.stored().selected_model_id.as_deref() == Some("base.en")
    });
    pump_until(&main, "the summary", || says(&ui, "Base English"));

    // ---- deleting asks first, in today's words ----
    in_row(&ui, "Tiny English", "Delete model", AccessibleRole::Button)
        .expect("Delete model")
        .invoke_accessible_default_action();
    pump(&main);
    assert!(ui.get_dialog_open());
    assert_eq!(ui.get_dialog().title, "Delete Tiny English?");
    assert_eq!(
        ui.get_dialog().message,
        "This frees 75 MiB on this device. You can download it again any time."
    );
    press(&ui, Key::Escape);
    assert!(!ui.get_dialog_open());
    assert!(
        !engine.calls().iter().any(|c| c.starts_with("delete")),
        "Escape keeps it"
    );
    in_row(&ui, "Tiny English", "Delete model", AccessibleRole::Button)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    // The dialog opens on Cancel.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump_until(&main, "the delete", || !ui.get_dialog_open());
    assert!(engine.calls().contains(&"delete tiny.en".to_string()));
    assert_eq!(
        engine.status_of("tiny.en"),
        Some(ModelStatus::NotDownloaded)
    );

    // ---- the keyboard brings a row below the box into view ----
    let last = "Large v3 Turbo (Multilingual)";
    assert!(
        row(&ui, last).is_none(),
        "the last row starts below the box"
    );
    // Tab from the Show list through the rows' controls.
    with_role(&ui, "Show", AccessibleRole::Combobox)
        .unwrap()
        .mock_single_click(PointerEventButton::Left);
    press(&ui, Key::Escape);
    let mut tabs = 0;
    while row(&ui, last).is_none() {
        assert!(tabs < 30, "Tab never brought {last} into view");
        press(&ui, Key::Tab);
        pump(&main);
        tabs += 1;
    }
    assert!(tabs > 3, "it took the keyboard to get there ({tabs} tabs)");

    // ---- the language and GPU lists, by keyboard in today's order ----
    // The catalog closes (a click, which leaves the focus on its toggle),
    // so the two cards under it come into the window.
    with_role(&ui, "Browse models", AccessibleRole::Button)
        .unwrap()
        .mock_single_click(PointerEventButton::Left);
    pump(&main);
    let language = with_role(&ui, "Language", AccessibleRole::Combobox).expect("Language");
    assert_eq!(language.accessible_value().as_deref(), Some("English"));
    assert_eq!(
        with_role(&ui, "Graphics card", AccessibleRole::Combobox)
            .expect("the card list")
            .accessible_value()
            .as_deref(),
        Some("Automatic")
    );
    // Whether `row`'s More is open (its description has the rest).
    let opened = |row: &str, rest: &str| {
        ElementHandle::find_by_accessible_label(&ui, row)
            .filter_map(|e| e.accessible_description())
            .any(|d| d.contains(rest))
    };
    let rows = [
        ("Language", "Auto-detect and anything but English"),
        ("Translate to English", "Needs a multilingual model."),
        (
            "Use GPU acceleration",
            "A big speedup for the larger models.",
        ),
    ];
    for (row, rest) in rows {
        assert!(!opened(row, rest), "{row}'s More starts closed");
        assert!(
            with_role(&ui, &format!("More about {row}"), AccessibleRole::Button).is_some(),
            "{row}'s More, by its name"
        );
    }
    // From the toggle, Tab by Tab, each row's More (Return opens it and
    // hands the focus to the row's control), then the control: the Language
    // list (Down picks the next language), the Translate switch (Space), the
    // GPU switch, and the card list (Down picks the first card).
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(opened(rows[0].0, rows[0].1), "Tab reaches Language's More");
    press(&ui, Key::DownArrow);
    pump(&main);
    assert!(
        engine
            .calls()
            .iter()
            .any(|c| c.starts_with("set language=")),
        "then the Language list: {:?}",
        engine.calls()
    );
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(
        opened(rows[1].0, rows[1].1),
        "Tab reaches Translate to English's More"
    );
    press(&ui, " ");
    pump(&main);
    assert!(engine.stored().translate, "then its switch");
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(
        opened(rows[2].0, rows[2].1),
        "Tab reaches Use GPU acceleration's More"
    );
    press(&ui, Key::Tab);
    press(&ui, Key::DownArrow);
    pump(&main);
    assert_eq!(
        engine.stored().gpu_device,
        Some(0),
        "then, past the GPU switch, the Graphics card list"
    );
    assert!(engine.stored().gpu, "Tab passed the GPU switch untouched");

    // ---- a refused save rolls back and says why ----
    let gpu = with_role(&ui, "Use GPU acceleration", AccessibleRole::Switch).expect("GPU");
    assert_eq!(gpu.accessible_checked(), Some(true));
    engine.fail_next("set", "Could not save the settings.");
    gpu.invoke_accessible_default_action();
    pump(&main);
    assert_eq!(
        with_role(&ui, "Use GPU acceleration", AccessibleRole::Switch)
            .unwrap()
            .accessible_checked(),
        Some(true),
        "the refused switch is back"
    );
    assert!(says(&ui, "Could not save the settings."));
    // The error line is read out at once (an assertive live region).
    assert_eq!(
        ElementHandle::find_by_accessible_label(&ui, "Could not save the settings.")
            .find(|e| e.accessible_role() == Some(AccessibleRole::Text))
            .and_then(|e| e.accessible_live_region()),
        Some(AccessibleLiveness::Assertive)
    );
    // Off: the card list waits, with today's note.
    with_role(&ui, "Use GPU acceleration", AccessibleRole::Switch)
        .unwrap()
        .invoke_accessible_default_action();
    pump(&main);
    assert!(!engine.stored().gpu);
    assert!(
        !says(&ui, "Could not save the settings."),
        "the next save clears it"
    );
    assert!(says(&ui, "Off because Use GPU acceleration is off."));

    // ---- the page's state goes with the page ----
    main.navigate(Page::Home);
    pump(&main);
    assert!(main.models().is_none());
    assert!(with_role(&ui, "Use GPU acceleration", AccessibleRole::Switch).is_none());
    main.close();
    pump(&main);
    assert!(!main.is_open());
}
