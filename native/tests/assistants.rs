//! The Assistants page in the main window on Slint's headless platform, on
//! the fixture engine (nothing is added, copied or deleted for real), in a
//! copy that shows unfinished pages: the empty page, adding one by keyboard
//! and by mouse, the dialog's own Tab order and Escape, the row turning to
//! Connected when it says hello, the levels with Everything asked first and
//! put back on cancel, Disconnect asked first, a new key for one that
//! waits, Open and Undo with both answers and where the focus goes, Review
//! opening Words at its Suggestions card, a note
//! deleted elsewhere, the taken pipe name, and the page's state going when
//! it closes. No accessible name, value or description ever holds a key.
//! One test, so the testing backend is set up once.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleLiveness, AccessibleRole, ElementHandle, ElementRoot};
use scribe_core::assistants::Level;
use scribe_core::events::CoreEvent;
use scribe_native::{
    nav::Page,
    pages::assistants::fixtures::{FixtureAssistants, Scene},
    pages::words::fixtures::{FixtureWords, reviews},
    state::ShellState,
    ui::AssistantsData,
    window::MainWindow,
};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, Model};

type Ui = scribe_native::ui::ScribeWindow;

/// Lets the page's engine thread finish, then runs what it queued for the
/// interface thread, as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..3 {
        if let Some(page) = main.assistants() {
            page.wait_idle();
        }
        if let Some(page) = main.words() {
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

fn with_role(ui: &Ui, label: &str, role: AccessibleRole) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label).find(|e| e.accessible_role() == Some(role))
}

fn button(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Button).unwrap_or_else(|| panic!("the {label} button"))
}

fn has_button(ui: &Ui, label: &str) -> bool {
    with_role(ui, label, AccessibleRole::Button).is_some()
}

fn level(ui: &Ui, label: &str) -> String {
    with_role(ui, label, AccessibleRole::Combobox)
        .unwrap_or_else(|| panic!("the {label} drop-down"))
        .accessible_value()
        .unwrap_or_default()
        .to_string()
}

fn text(ui: &Ui, label: &str) -> Option<ElementHandle> {
    with_role(ui, label, AccessibleRole::Text)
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

/// Shift+Tab as Windows sends it: Shift held, then Tab.
fn shift_tab(ui: &Ui) {
    let shift: slint::SharedString = Key::Shift.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    press(ui, Key::Tab);
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: shift });
}

/// Everything a screen reader could read of the window.
fn spoken(ui: &Ui) -> String {
    ui.root_element()
        .query_descendants()
        .find_all()
        .into_iter()
        .flat_map(|e| {
            [
                e.accessible_label(),
                e.accessible_value(),
                e.accessible_description(),
            ]
        })
        .flatten()
        .map(|text| format!("{text}\n"))
        .collect()
}

#[test]
fn the_assistants_page_works_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
    main.show_unfinished_pages();
    let engine = Arc::new(FixtureAssistants::new(None));
    main.use_assistants(engine.clone());
    let words = Arc::new(FixtureWords::new(None));
    words.set_review(reviews::many());
    main.use_words(words);
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    // Tall enough that nothing has to be scrolled to.
    ui.window()
        .set_size(slint::LogicalSize::new(1120.0, 1400.0));
    assert!(main.assistants().is_none(), "no page state before it opens");
    main.navigate(Page::Assistants);
    pump(&main);
    assert!(main.assistants().is_some());
    assert_eq!(ui.get_page_title(), "Assistants");
    let data = ui.global::<AssistantsData>();

    // ---- no assistant yet ----
    for card in ["Connected assistants", "Activity"] {
        assert!(
            with_role(&ui, card, AccessibleRole::Groupbox).is_some(),
            "the {card} card"
        );
    }
    for line in [
        "Let Claude, Codex and others on this PC use your dictations and notes.",
        "No assistant can use Scribe. Add one to search your dictations, save notes and fix words from a chat.",
        "What an assistant reads is sent to the company that runs it. Any connected assistant can also see your word lists.",
        "Nothing yet.",
        "Scribe keeps this list for 30 days.",
    ] {
        assert!(text(&ui, line).is_some(), "{line}");
    }

    // ---- adding one, by keyboard ----
    click(&button(&ui, "Add assistant"));
    pump(&main);
    assert!(with_role(&ui, "Add an assistant", AccessibleRole::Groupbox).is_some());
    assert_eq!(level(&ui, "Which assistant?"), "Claude Code");
    // The kind has the focus: Down goes to the next one, and the name with
    // it. Tab: the name, Cancel, Copy setup and round again.
    press(&ui, Key::DownArrow);
    press(&ui, Key::DownArrow);
    pump(&main);
    assert_eq!(level(&ui, "Which assistant?"), "Codex");
    assert_eq!(data.get_dialog_name(), "Codex");
    press(&ui, Key::Tab);
    press(&ui, Key::End);
    press(&ui, "!");
    pump(&main);
    assert_eq!(data.get_dialog_name(), "Codex!");
    // An own name stays when the kind changes.
    shift_tab(&ui);
    press(&ui, Key::DownArrow);
    pump(&main);
    assert_eq!(level(&ui, "Which assistant?"), "Claude Desktop");
    assert_eq!(data.get_dialog_name(), "Codex!");
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    // Cancel, by its key: nothing was added.
    press(&ui, Key::Return);
    pump(&main);
    assert!(!data.get_dialog_open());
    assert!(engine.calls().is_empty(), "{:?}", engine.calls());

    // Enter in the name adds it and copies its setup.
    click(&button(&ui, "Add assistant"));
    pump(&main);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(
        engine.calls(),
        ["add Claude Code", "copy-setup claude-code"]
    );
    assert!(with_role(&ui, "Connect Claude Code", AccessibleRole::Groupbox).is_some());
    let copied = text(
        &ui,
        "Copied. Paste it into a terminal, then start a new chat.",
    )
    .expect("what to do with it");
    assert_eq!(
        copied.accessible_live_region(),
        Some(AccessibleLiveness::Polite)
    );
    assert!(text(&ui, "This text holds a private key. Don't share it.").is_some());
    assert!(!spoken(&ui).contains("fixture-key"), "the key is nowhere");
    // Its row is there already, on today only, and waits.
    assert_eq!(level(&ui, "Claude Code: Dictations"), "Today only");
    assert_eq!(level(&ui, "Claude Code: Notes"), "Today only");
    assert!(text(&ui, "Waiting for its first start").is_some());
    // The first hello turns both over.
    engine.hello("Claude Code");
    main.assistants()
        .unwrap()
        .on_event(&CoreEvent::AssistantsChanged);
    pump(&main);
    assert!(text(&ui, "Connected").is_some(), "the dialog");
    assert!(
        text(&ui, "Connected - not used yet").is_some(),
        "and the row"
    );
    assert!(!has_button(&ui, "Copy setup for Claude Code"));
    // Tab from Done to Copy again, which copies the same text once more;
    // Escape closes, and with it the key is gone.
    press(&ui, Key::Tab);
    press(&ui, " ");
    pump(&main);
    assert_eq!(engine.calls()[2], "copy-setup claude-code");
    press(&ui, Key::Escape);
    pump(&main);
    assert!(!data.get_dialog_open());
    data.invoke_copy_again();
    pump(&main);
    assert_eq!(engine.calls().len(), 3, "nothing left to copy");

    // ---- a refused one ----
    click(&button(&ui, "Add assistant"));
    pump(&main);
    assert_eq!(data.get_dialog_name(), "Claude Code 2");
    engine.fail_next("Give the assistant a name of up to 60 characters.");
    click(&button(&ui, "Copy setup"));
    pump(&main);
    assert!(data.get_dialog_open() && !data.get_dialog_finished());
    let refused = text(&ui, "Give the assistant a name of up to 60 characters.").expect("why not");
    assert_eq!(
        refused.accessible_live_region(),
        Some(AccessibleLiveness::Assertive)
    );
    press(&ui, Key::Escape);
    pump(&main);

    // ---- the levels ----
    engine.set_scene(Scene::Many);
    main.assistants().unwrap().refresh();
    pump(&main);
    let calls = engine.calls().len();
    let since = |from: usize| engine.calls()[from..].to_vec();
    // The closed dialog gave the focus back to Add assistant. Tab: the first
    // row's Disconnect, Dictations and Notes.
    for _ in 0..3 {
        press(&ui, Key::Tab);
    }
    // Down from Today only is Everything: asked first, the level as it was.
    press(&ui, Key::DownArrow);
    pump(&main);
    assert_eq!(since(calls), ["oldest notes"]);
    assert!(ui.get_dialog_open(), "the question");
    let dialog = ui.get_dialog();
    assert_eq!(dialog.title, "Let Claude Code read everything?");
    assert_eq!(
        dialog.message,
        "It can read all notes Scribe still has, back to Mar 3."
    );
    assert_eq!(dialog.confirm, "Allow");
    assert_eq!(level(&ui, "Claude Code: Notes"), "Today only");
    press(&ui, Key::Escape);
    pump(&main);
    assert!(!ui.get_dialog_open());
    assert_eq!(level(&ui, "Claude Code: Notes"), "Today only");
    assert_eq!(engine.assistants()[0].notes, Level::Today);
    // It starts on Cancel: a stray Enter allows nothing.
    press(&ui, Key::DownArrow);
    pump(&main);
    assert!(ui.get_dialog_open(), "asked again");
    press(&ui, Key::Return);
    pump(&main);
    assert!(!ui.get_dialog_open());
    assert_eq!(level(&ui, "Claude Code: Notes"), "Today only");
    assert_eq!(engine.assistants()[0].notes, Level::Today);
    // Allowed, by keyboard: Tab, then Enter.
    press(&ui, Key::DownArrow);
    pump(&main);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(engine.assistants()[0].notes, Level::Everything);
    data.invoke_notes_chosen("claude".into(), 1);
    pump(&main);
    assert_eq!(engine.assistants()[0].notes, Level::Today);
    // And by mouse.
    data.invoke_notes_chosen("claude".into(), 2);
    pump(&main);
    click(&button(&ui, "Allow"));
    pump(&main);
    assert!(!ui.get_dialog_open());
    assert_eq!(level(&ui, "Claude Code: Notes"), "Everything");
    assert_eq!(engine.assistants()[0].notes, Level::Everything);
    // Less is stored at once; a refused one goes back and says why.
    data.invoke_notes_chosen("claude".into(), 0);
    pump(&main);
    assert_eq!(level(&ui, "Claude Code: Notes"), "Off");
    assert_eq!(engine.assistants()[0].notes, Level::Off);
    engine.fail_next("The database is locked.");
    data.invoke_notes_chosen("claude".into(), 1);
    pump(&main);
    assert_eq!(level(&ui, "Claude Code: Notes"), "Off");
    assert!(text(&ui, "The database is locked.").is_some());
    click(&button(&ui, "Refresh"));
    pump(&main);
    assert!(text(&ui, "The database is locked.").is_none());

    // ---- a new key for one that waits ----
    let calls = engine.calls().len();
    click(&button(&ui, "Copy setup for Codex"));
    pump(&main);
    assert!(with_role(&ui, "Make a new key?", AccessibleRole::Groupbox).is_some());
    assert_eq!(level(&ui, "Which assistant?"), "Codex", "guessed");
    // Tab: Cancel, New key and round to the kind again.
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::DownArrow);
    pump(&main);
    assert_eq!(level(&ui, "Which assistant?"), "Claude Desktop");
    shift_tab(&ui);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(since(calls), ["new-key codex", "copy-setup claude-desktop"]);
    click(&button(&ui, "Done"));
    pump(&main);
    assert!(!data.get_dialog_open());

    // ---- disconnecting ----
    let calls = engine.calls().len();
    click(&button(&ui, "Disconnect Codex"));
    pump(&main);
    assert!(ui.get_dialog_open() && ui.get_dialog().danger);
    assert_eq!(ui.get_dialog().title, "Disconnect Codex?");
    press(&ui, Key::Escape);
    pump(&main);
    assert!(since(calls).is_empty(), "Escape disconnects nothing");
    click(&button(&ui, "Disconnect Codex"));
    pump(&main);
    click(&button(&ui, "Disconnect"));
    pump(&main);
    assert_eq!(since(calls), ["disconnect codex"]);
    assert!(!ui.get_dialog_open());
    assert!(text(&ui, "Codex is disconnected.").is_some());
    assert!(!has_button(&ui, "Disconnect Codex"));
    assert_eq!(data.get_assistants().row_count(), 3);

    // ---- the activity ----
    let calls = engine.calls().len();
    click(&button(&ui, "Open the note Site launch"));
    pump(&main);
    assert_eq!(since(calls), ["open-note note-12"]);
    // Tab: Undo, by its key. The answer takes the focus the button had, so
    // the next Tab goes on from there.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(since(calls)[1..], ["undo-note note-12"]);
    let removed = text(&ui, "Note removed.").expect("the answer");
    assert_eq!(
        removed.accessible_live_region(),
        Some(AccessibleLiveness::Polite)
    );
    assert!(!has_button(&ui, "Open the note Site launch"));
    // The next stop is Review: Words, with its Suggestions card in view in a
    // short window.
    press(&ui, Key::Tab);
    press(&ui, " ");
    ui.window().set_size(slint::LogicalSize::new(1120.0, 420.0));
    pump(&main);
    assert_eq!(ui.get_page_title(), "Words");
    assert!(main.assistants().is_none());
    let card = with_role(&ui, "Suggestions", AccessibleRole::Groupbox).expect("the card");
    let top = card.absolute_position().y;
    assert!(top > 0.0 && top < 200.0, "the card's top is at {top}");
    assert!(with_role(&ui, "Waiting suggestions", AccessibleRole::List).is_some());
    assert_eq!(
        engine.calls().len(),
        calls + 2,
        "it asked the engine nothing"
    );
    ui.window()
        .set_size(slint::LogicalSize::new(1120.0, 1400.0));
    main.navigate(Page::Assistants);
    pump(&main);
    engine.set_backed_up(true);
    click(&button(
        &ui,
        "Undo: remove the note Questions for the paint shop",
    ));
    pump(&main);
    assert!(
        text(
            &ui,
            "Note removed. It was already backed up, so a copy stays in your GitHub history."
        )
        .is_some()
    );
    // A note deleted in History meanwhile.
    engine.set_scene(Scene::One);
    main.assistants().unwrap().refresh();
    pump(&main);
    main.navigate(Page::Home);
    pump(&main);
    main.navigate(Page::Assistants);
    pump(&main);
    engine.delete_notes();
    click(&button(&ui, "Undo: remove the note Site launch"));
    pump(&main);
    assert!(text(&ui, "This note was already deleted.").is_some());
    assert!(!has_button(&ui, "Open the note Site launch"));

    // ---- a long activity ----
    engine.set_scene(Scene::Long);
    main.assistants().unwrap().refresh();
    pump(&main);
    assert_eq!(data.get_activity().row_count(), 50);
    data.invoke_show_more();
    data.invoke_show_more();
    pump(&main);
    assert_eq!(data.get_activity().row_count(), 130);
    assert!(!has_button(&ui, "Show more activity"));

    // ---- something else holds the pipe's name ----
    engine.set_scene(Scene::One);
    engine.set_unreachable(true);
    main.assistants().unwrap().refresh();
    pump(&main);
    assert!(
        text(&ui, "Assistants can't connect to this Scribe, because another program is using its connection. Close that program, then restart Scribe.")
            .is_some()
    );

    // ---- closing ----
    // With its dialog open: the dialog and the key go with the page.
    click(&button(&ui, "Add assistant"));
    pump(&main);
    main.navigate(Page::Home);
    pump(&main);
    assert!(main.assistants().is_none());
    assert!(!data.get_dialog_open());
    assert_eq!(data.get_assistants().row_count(), 0);
    assert_eq!(data.get_activity().row_count(), 0);
    assert_eq!(data.get_dialog_name(), "");
    main.navigate(Page::Assistants);
    pump(&main);
    main.close();
    pump(&main);
    assert!(!main.is_open());
    assert!(main.assistants().is_none());
}
