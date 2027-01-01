//! The Timeline in the main window on Slint's headless platform, on the
//! fixture engine (invented talk; nothing is heard, copied or deleted for
//! real): the day's rows as a screen reader hears them, the header's states
//! and questions, the menus by keyboard, ticking and deleting with Undo in a
//! notice, new words for a phrase, a conversation's title, the search and
//! where it leads, "Delete the last 10 minutes?" with Cancel first, its own
//! Tab order and its Undo, the same question from the key, a dictation's way
//! to History, news showing up by itself, and the page's state going when it
//! closes. One test, so the testing backend is set up once.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleLiveness, AccessibleRole, ElementHandle, ElementRoot};
use scribe_core::ambient::pages::DELETE_LAST_ROUTE;
use scribe_native::{
    nav::Page,
    pages::history::fixtures::{FixtureHistory, FixturePlayer},
    pages::history::model::{Tab, Zone},
    pages::timeline::fixtures::{FixtureTimeline, Scene, now, now_named},
    pages::timeline::model::hours_west,
    state::ShellState,
    ui::TimelineData,
    window::{MainWindow, Way},
};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, Model};

type Ui = scribe_native::ui::ScribeWindow;

/// Lets the page's engine thread finish, then runs what it queued for the
/// interface thread, as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..3 {
        if let Some(page) = main.timeline() {
            page.wait_idle();
        }
        if let Some(page) = main.history() {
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

/// Pumps until `there`: an undo runs on a thread of its own.
fn wait(main: &MainWindow, what: &str, there: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !there() {
        assert!(std::time::Instant::now() < deadline, "waited for {what}");
        pump(main);
    }
    pump(main);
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

/// Whether a dialog has a "Close", beside the title bar's.
fn dialog_has_close(ui: &Ui) -> bool {
    let named = ElementHandle::find_by_accessible_label(ui, "Close");
    let buttons = named.filter(|e| e.accessible_role() == Some(AccessibleRole::Button));
    buttons.count() == 2
}

fn tick_box(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Checkbox).unwrap_or_else(|| panic!("the {label} box"))
}

fn says(ui: &Ui, label: &str) -> bool {
    with_role(ui, label, AccessibleRole::Text).is_some()
}

fn row(ui: &Ui, label: &str) -> bool {
    with_role(ui, label, AccessibleRole::ListItem).is_some()
}

fn dialog(ui: &Ui, title: &str) -> bool {
    with_role(ui, title, AccessibleRole::Groupbox).is_some()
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

const GARDEN: &str = "\"So if the beds go along the fence, they get sun until about four.\", \
                      2:02 - 2:31 PM, 29 min";
const LAST: &str = "Delete the last 10 minutes?";

/// A call that is asked about, recorded, stopped and deleted, by mouse and by
/// keyboard.
fn a_recorded_call(main: &MainWindow, ui: &Ui, engine: &FixtureTimeline) {
    let count = |call: &str| engine.calls().iter().filter(|c| *c == call).count();
    let refresh = || {
        main.timeline().unwrap().refresh();
        pump(main);
    };
    engine.set_scene(Scene::Day);
    engine.set_now(now_named("call-records").unwrap());
    refresh();
    for answer in [
        "Yes, record this call",
        "Yes, keep listening",
        "Pause for this call",
    ] {
        assert!(has_button(ui, answer), "{answer}");
    }
    // One that can't be taken says so and can be given again.
    engine.fail_next("No.");
    click(&button(ui, "Yes, record this call"));
    pump(main);
    assert!(has_button(ui, "Yes, record this call"));
    assert_eq!(count("answer record-this-call"), 1);

    // It is recorded: the page says what is saved, and has Stop.
    engine.set_scene(Scene::Call);
    refresh();
    assert!(says(ui, "Recording Discord"));
    assert!(says(
        ui,
        "Saving your microphone and Discord's sound. The room is not listened to."
    ));
    assert!(row(ui, "Them, 7:32:08, Hey, how did the move go?"));
    assert!(row(ui, "Me, 7:32:24, Yes please. I'll make lunch."));
    click(&button(ui, "Stop"));
    pump(main);
    assert_eq!(count("stop-recording Discord"), 1);
    assert!(says(ui, "Listening since 2:50 PM"));
    assert!(!says(ui, "Recording Discord"));

    // Over: closed, with its hours; opened by keyboard; deleted whole.
    engine.set_scene(Scene::CallOver);
    refresh();
    main.navigate(Page::Home);
    main.navigate(Page::Timeline);
    pump(main);
    let call = "Call in Discord, 7:32 - 8:14 PM, 42 min";
    click(&button(ui, call));
    press(ui, Key::Return);
    press(ui, " ");
    pump(main);
    assert_eq!(button(ui, call).accessible_expanded(), Some(true));
    click(&button(ui, "More for Call in Discord"));
    pump(main);
    click(&button(ui, "Delete"));
    pump(main);
    assert_eq!(count("delete-call"), 1);
    assert!(!has_button(ui, call));
    engine.set_now(now_named("listening").unwrap());
}

#[test]
fn the_timeline_works_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
    let engine = Arc::new(FixtureTimeline::showing(Scene::Day));
    main.use_timeline(engine.clone(), Arc::new(FixturePlayer::new(None, true)));
    main.set_timeline_zone(Zone::Fixed(hours_west(8)));
    main.use_history(
        Arc::new(FixtureHistory::new(3, None)),
        Arc::new(FixturePlayer::new(None, true)),
    );
    // The key, with the window closed. The minutes count back from the press,
    // however long the window took: the fixture's clock is past it.
    let pressed = now() - chrono::TimeDelta::minutes(4);
    main.go(Way::of(Some(DELETE_LAST_ROUTE), pressed)).unwrap();
    let ui = main.window().expect("the key opened it");
    pump(&main);
    assert_eq!(main.page(), Page::Timeline);
    assert!(dialog(&ui, LAST));
    let asked = main.timeline().unwrap().model().last.unwrap().asked;
    assert_eq!(asked, pressed);
    press(&ui, Key::Escape);
    pump(&main);
    assert!(engine.calls().iter().all(|call| !call.contains("delete")));
    main.navigate(Page::Home);
    // Tall enough for an open conversation's 65 lines: what is scrolled out
    // of the list can't be found.
    ui.window()
        .set_size(slint::LogicalSize::new(1120.0, 2600.0));
    assert!(main.timeline().is_none(), "no page state before it opens");
    main.navigate(Page::Timeline);
    pump(&main);
    assert_eq!(ui.get_page_title(), "Timeline");
    let data = ui.global::<TimelineData>();

    // ---- a day, the morning first ----
    let status = with_role(&ui, "Listening since 2:50 PM", AccessibleRole::Text).expect("how");
    assert_eq!(
        status.accessible_live_region(),
        Some(AccessibleLiveness::Polite)
    );
    assert!(with_role(&ui, "Timeline of Mon, Dec 28", AccessibleRole::List).is_some());
    assert!(row(
        &ui,
        "Not listening: Scribe was closed, Midnight - 9:12 AM"
    ));
    assert!(row(&ui, "Not listening: PC locked, 2:31 - 2:50 PM"));
    assert!(row(
        &ui,
        "Note, 10:26 AM, Buy wood screws and a longer level before Saturday."
    ));
    let morning = button(&ui, "Plans for the garage shelves, 9:14 - 9:52 AM, 38 min");
    let garden = button(&ui, GARDEN);
    assert!(morning.absolute_position().y < garden.absolute_position().y);

    // ---- a conversation opens to its phrases ----
    click(&garden);
    pump(&main);
    assert_eq!(button(&ui, GARDEN).accessible_expanded(), Some(true));
    assert!(row(&ui, "2:03:05, Hang on, the door."));
    click(&button(&ui, "Show 15 more phrases"));
    pump(&main);
    assert_eq!(data.get_rows().row_count(), 8 + 65);
    // By keyboard it closes again.
    click(&button(&ui, GARDEN));
    press(&ui, Key::Return);
    press(&ui, " ");
    pump(&main);
    assert_eq!(data.get_rows().row_count(), 8);
    press(&ui, " ");
    pump(&main);

    // ---- what is said meanwhile shows up by itself, and the focus stays ----
    click(&button(
        &ui,
        "\"Is the kettle on already?\", 2:54 PM - now, 12 min",
    ));
    pump(&main);
    engine.pass(5);
    engine.say("One more thing.");
    i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(3));
    slint::platform::update_timers_and_animations();
    pump(&main);
    assert!(
        data.get_rows()
            .iter()
            .any(|row| row.text == "One more thing.")
    );
    press(&ui, " ");
    pump(&main);
    assert!(
        data.get_rows()
            .iter()
            .all(|row| row.text != "One more thing."),
        "the conversation had kept the focus"
    );

    // ---- ticking, deleting, Undo ----
    let first = "Select: Right, and the hose already reaches that side.";
    click(&tick_box(&ui, first));
    click(&tick_box(&ui, "Select: Hang on, the door."));
    pump(&main);
    assert!(says(&ui, "2 phrases selected"));
    assert_eq!(tick_box(&ui, first).accessible_checked(), Some(true));
    click(&button(&ui, "Copy"));
    pump(&main);
    assert!(says(&ui, "Copied."), "{:?}", engine.calls());
    click(&button(&ui, "Delete"));
    pump(&main);
    assert_eq!(engine.calls().last().unwrap(), "delete p4001,p4002");
    assert!(!row(&ui, "2:03:05, Hang on, the door."));
    assert!(!says(&ui, "2 phrases selected"));
    assert!(says(&ui, "2 phrases deleted."));
    click(&button(&ui, "Undo"));
    wait(&main, "the undo", || {
        row(&ui, "2:03:05, Hang on, the door.")
    });
    assert_eq!(engine.calls().last().unwrap(), "undo 1");

    // ---- the menus by keyboard ----
    engine.set_asks_when_away(true);
    main.timeline().unwrap().refresh();
    pump(&main);
    let more = button(&ui, "More ways to pause");
    click(&more);
    pump(&main);
    assert!(data.get_menu_open());
    for item in [
        "Pause for 15 minutes",
        "Pause for 1 hour",
        "Pause for a guest",
        "For 1 hour",
        "For 2 hours",
        "Until I lock the PC",
    ] {
        assert!(has_button(&ui, item), "{item}");
    }
    assert!(says(&ui, "Don't ask if I'm still here"));
    // The first has the focus. Up from it is the last; the heading between
    // is passed by.
    press(&ui, Key::UpArrow);
    press(&ui, Key::UpArrow);
    press(&ui, Key::UpArrow);
    press(&ui, Key::UpArrow);
    press(&ui, Key::Return);
    pump(&main);
    assert!(!data.get_menu_open());
    assert_eq!(engine.calls().last().unwrap(), "guest");
    // Closed without a choice, the focus is back on its button.
    let calls = engine.calls().len();
    engine.set_now(now_named("listening").unwrap());
    main.timeline().unwrap().refresh();
    pump(&main);
    click(&button(&ui, "More ways to pause"));
    pump(&main);
    press(&ui, Key::Escape);
    pump(&main);
    assert!(!data.get_menu_open());
    press(&ui, " ");
    pump(&main);
    assert!(data.get_menu_open(), "the focus had come back");
    press(&ui, Key::Escape);
    pump(&main);
    assert_eq!(engine.calls().len(), calls);

    // ---- paused, and the questions ----
    click(&button(&ui, "Pause"));
    pump(&main);
    assert_eq!(engine.calls().last().unwrap(), "pause");
    assert!(!has_button(&ui, "Pause") && !has_button(&ui, "More ways to pause"));
    click(&button(&ui, "Resume"));
    pump(&main);
    assert_eq!(engine.calls().last().unwrap(), "resume");
    for (state, title, choice, call) in [
        (
            "call",
            "Call in Discord. Has everyone agreed to be recorded?",
            "Pause for this call",
            "answer pause-for-this-call",
        ),
        (
            "guest",
            "Is everyone all right with recording?",
            "Everyone said yes",
            "answer everyone-said-yes",
        ),
    ] {
        engine.set_now(now_named(state).unwrap());
        main.timeline().unwrap().refresh();
        pump(&main);
        assert!(dialog(&ui, title), "{title}");
        assert!(!has_button(&ui, "Resume") && !has_button(&ui, "Pause"));
        click(&button(&ui, choice));
        pump(&main);
        assert_eq!(engine.calls().last().unwrap(), call);
        assert!(!dialog(&ui, title));
    }

    // ---- new words for a phrase ----
    engine.set_now(now_named("listening").unwrap());
    main.timeline().unwrap().refresh();
    pump(&main);
    click(&button(&ui, "Edit: Hang on, the door."));
    pump(&main);
    assert!(dialog(&ui, "Edit phrase"));
    // The field has the focus; Tab: Cancel, Save, and round again.
    press(&ui, Key::End);
    press(&ui, "!");
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert!(!dialog(&ui, "Edit phrase"));
    assert!(row(&ui, "2:03:05, Hang on, the door.!, Edited"));
    click(&button(&ui, "Edit: Hang on, the door.!"));
    pump(&main);
    assert!(says(&ui, "Heard: Hang on, the door."));
    // Now Tab passes Restore first.
    press(&ui, Key::Tab);
    press(&ui, " ");
    pump(&main);
    assert!(row(&ui, "2:03:05, Hang on, the door."));

    // ---- a title ----
    click(&button(&ui, "More for \"The soup needs something sour\""));
    pump(&main);
    click(&button(&ui, "Rename"));
    pump(&main);
    assert!(dialog(&ui, "Rename conversation"));
    for letter in ["S", "o", "u", "p"] {
        press(&ui, letter);
    }
    press(&ui, Key::Return);
    pump(&main);
    assert!(has_button(&ui, "Soup, 10:40 - 11:05 AM, 25 min"));
    // Escape leaves a title as it is.
    let calls = engine.calls().len();
    click(&button(&ui, "More for Soup"));
    pump(&main);
    click(&button(&ui, "Rename"));
    pump(&main);
    press(&ui, "x");
    press(&ui, Key::Escape);
    pump(&main);
    assert!(!dialog(&ui, "Rename conversation"));
    assert_eq!(engine.calls().len(), calls);

    // ---- days ----
    click(&button(&ui, "Previous day"));
    pump(&main);
    assert_eq!(data.get_day_text(), "Sun, Dec 27");
    assert!(has_button(
        &ui,
        "What to cook on Friday, 6:30 - 6:52 PM, 22 min"
    ));
    click(&button(&ui, "Next day"));
    pump(&main);
    assert!(data.get_is_today());
    click(&button(&ui, "Next day"));
    click(&button(&ui, "Previous day"));
    pump(&main);
    assert_eq!(data.get_day_text(), "Sun, Dec 27", "tomorrow is no day");
    click(&button(&ui, "Today"));
    pump(&main);
    assert!(data.get_is_today());

    // ---- the search leads to the line, in view ----
    let field = with_role(&ui, "Search all days", AccessibleRole::TextInput).expect("the search");
    click(&field);
    for letter in "garlic".chars() {
        press(&ui, letter.to_string());
    }
    pump(&main);
    click(&button(&ui, "Dec 27, 6:30 PM, Only with more garlic."));
    pump(&main);
    assert_eq!(data.get_query(), "");
    assert_eq!(data.get_day_text(), "Sun, Dec 27");
    assert!(row(&ui, "6:30:20, Only with more garlic."));
    main.timeline().unwrap().go_to_today();
    pump(&main);
    ui.window().set_size(slint::LogicalSize::new(1120.0, 620.0));
    // Far down in its conversation, past what shows at first.
    main.timeline().unwrap().search("screws");
    pump(&main);
    main.timeline().unwrap().open_found("p4059");
    pump(&main);
    // The look makes the rows, as drawing the window does.
    let list = with_role(&ui, "Timeline of Mon, Dec 28", AccessibleRole::List).unwrap();
    pump(&main);
    let (top, bottom) = (
        list.absolute_position().y,
        list.absolute_position().y + list.size().height,
    );
    let rows: Vec<(String, f32, f32)> = ui
        .root_element()
        .query_descendants()
        .match_accessible_role(AccessibleRole::ListItem)
        .find_all()
        .into_iter()
        .map(|e| {
            let y = e.absolute_position().y;
            let label = e.accessible_label().unwrap_or_default();
            (label.to_string(), y, y + e.size().height)
        })
        .collect();
    assert!(
        rows.iter().any(|(label, from, to)| {
            label.starts_with("2:28:45") && *from >= top - 1.0 && *to <= bottom + 1.0
        }),
        "the found line is not in view, {top} to {bottom}: {rows:?}, asked for {:?}",
        data.get_reveal()
    );
    ui.window()
        .set_size(slint::LogicalSize::new(1120.0, 2600.0));

    // ---- the last 10 minutes ----
    engine.set_scene(Scene::Day);
    main.navigate(Page::Home);
    main.navigate(Page::Timeline);
    pump(&main);
    let calls = engine.calls().len();
    let since = |from: usize| engine.calls()[from..].to_vec();
    // Cancel has the focus: Enter deletes nothing, nor does Escape.
    for key in [Key::Return, Key::Escape] {
        click(&button(&ui, "Delete last 10 minutes"));
        pump(&main);
        assert!(dialog(&ui, LAST));
        press(&ui, key);
        pump(&main);
        assert!(!dialog(&ui, LAST));
    }
    assert!(since(calls).is_empty(), "{:?}", since(calls));
    // From the key, on another page.
    main.navigate(Page::Home);
    main.ask_delete_last_minutes(now());
    pump(&main);
    assert_eq!(ui.get_page_title(), "Timeline");
    assert!(dialog(&ui, LAST));
    let range = "2:56 to 3:06 PM: 3 phrases and 1 dictation. Their text and audio go from the \
                 Timeline.";
    assert!(says(&ui, range));
    let candles = "Ask Sam to bring the candles.";
    assert!(!says(&ui, candles), "closed at first");
    let also = "Also delete the dictation from History";
    assert_eq!(tick_box(&ui, also).accessible_checked(), Some(false));
    // Back from Cancel: the box, which Space ticks, and the lines.
    shift_tab(&ui);
    press(&ui, " ");
    shift_tab(&ui);
    press(&ui, " ");
    pump(&main);
    assert!(says(&ui, candles));
    assert_eq!(tick_box(&ui, also).accessible_checked(), Some(true));
    // Tab: the lines, the box, Cancel, Delete.
    for _ in 0..4 {
        press(&ui, Key::Tab);
    }
    press(&ui, Key::Return);
    pump(&main);
    assert!(!dialog(&ui, LAST));
    assert_eq!(since(calls), ["delete-last 600"]);
    assert!(says(&ui, "Last 10 minutes deleted."));
    // History keeps its copy while Undo is there, and loses it after.
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(9_000));
    pump(&main);
    assert_eq!(since(calls).len(), 1);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(2_000));
    slint::platform::update_timers_and_animations();
    wait(&main, "History's copy to go", || {
        engine.calls().last().unwrap() == "delete-in-history entry-4"
    });

    // ---- nothing to delete: only "Close", which has the focus ----
    engine.set_scene(Scene::Quiet);
    engine.set_now(now_named("paused").unwrap());
    main.navigate(Page::Home);
    main.navigate(Page::Timeline);
    pump(&main);
    let calls = engine.calls().len();
    let nothing = "Nothing to delete. Scribe is not listening.";
    for key in [Key::Return, Key::Escape] {
        main.ask_delete_last_minutes(now());
        pump(&main);
        assert!(dialog(&ui, LAST) && says(&ui, nothing));
        assert!(dialog_has_close(&ui));
        assert!(!has_button(&ui, "Cancel") && !has_button(&ui, "Delete"));
        // Tab has nowhere else to go.
        press(&ui, Key::Tab);
        press(&ui, key);
        pump(&main);
        assert!(!dialog(&ui, LAST));
    }
    // Something is said while it is open: Delete is back, and Cancel has the
    // focus. Gone again, it does not keep the focus.
    main.ask_delete_last_minutes(now());
    pump(&main);
    engine.set_now(now_named("listening").unwrap());
    main.timeline().unwrap().refresh();
    pump(&main);
    assert!(has_button(&ui, "Cancel") && has_button(&ui, "Delete"));
    assert!(!dialog_has_close(&ui));
    press(&ui, Key::Tab);
    engine.set_now(now_named("paused").unwrap());
    main.timeline().unwrap().refresh();
    pump(&main);
    assert!(dialog_has_close(&ui) && !has_button(&ui, "Delete"));
    engine.say("It is said after all.");
    main.timeline().unwrap().refresh();
    pump(&main);
    assert!(says(
        &ui,
        "2:56 to 3:06 PM: 1 phrase. Its text and audio go from the Timeline."
    ));
    assert!(has_button(&ui, "Delete"));
    press(&ui, Key::Return);
    pump(&main);
    assert!(!dialog(&ui, LAST));
    assert!(since(calls).is_empty(), "{:?}", since(calls));
    engine.set_scene(Scene::Day);
    main.timeline().unwrap().refresh();
    pump(&main);

    // ---- a refused command says why ----
    engine.fail_next("The database is locked.");
    click(&button(&ui, "Pause"));
    pump(&main);
    assert!(has_button(&ui, "Refresh"));
    click(&button(&ui, "Refresh"));
    pump(&main);
    assert!(!has_button(&ui, "Refresh"));

    // ---- a dictation's way to History ----
    click(&button(&ui, "In History"));
    pump(&main);
    assert_eq!(ui.get_page_title(), "History");
    assert_eq!(main.history().unwrap().model().tab, Tab::Notes);

    // ---- not set up ----
    engine.set_scene(Scene::Off);
    main.navigate(Page::Timeline);
    pump(&main);
    assert!(says(&ui, "Listening is off"));
    assert!(has_button(&ui, "Set up listening"));
    assert!(!has_button(&ui, "Delete last 10 minutes"));

    a_recorded_call(&main, &ui, &engine);

    // ---- closing: nothing of what was said stays ----
    engine.set_scene(Scene::Day);
    main.timeline().unwrap().refresh();
    pump(&main);
    main.timeline().unwrap().ask_last_minutes_now();
    pump(&main);
    main.navigate(Page::Home);
    pump(&main);
    assert!(main.timeline().is_none());
    assert_eq!(data.get_rows().row_count(), 0);
    assert_eq!(data.get_last_said().row_count(), 0);
    assert!(!data.get_last_open());
    main.navigate(Page::Timeline);
    pump(&main);
    main.close();
    pump(&main);
    assert!(!main.is_open());
    assert!(main.timeline().is_none());
}
