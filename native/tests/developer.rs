//! The Developer page in the main window on Slint's headless platform, on
//! the fixture engine: it is in the sidebar only while "Developer settings"
//! is on and leaving it on Home when turned off, its "Window resolution"
//! card shows the window's size in logical and device pixels and follows a
//! resize and a change of scale, each "More" opens its words by mouse and by
//! keyboard (Tab, Shift+Tab, Enter, Space), "Load production defaults"
//! reaches the engine by mouse, by keyboard and by a screen reader, says
//! "Loading..." and waits while it runs, and shows today's line after it
//! (the success sentence, the count of binds it could not register, or the
//! refusal's words), a copy without global hotkeys says so and never loads,
//! a stable build shows no "Developer hotkeys" card, and the page's state
//! goes when the page closes.
//! One test, so the testing backend is set up once.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_core::{events::CoreEvent, settings::AppSettings};
use scribe_native::{
    nav::Page,
    pages::developer::{fixtures::FixtureDeveloper, model::LOADED},
    state::ShellState,
    ui::Theme,
    update_fonts::UpdateFonts,
    window::MainWindow,
};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
type Ui = scribe_native::ui::ScribeWindow;

const LOAD: &str = "Load production defaults";

/// Lets the page's engine thread finish, then runs what it queued for the
/// interface thread, as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..4 {
        if let Some(page) = main.developer() {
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

/// Runs what was queued for the interface thread without waiting on the
/// page's engine thread (while the fixture holds a load).
fn pump_ui() {
    slint::invoke_from_event_loop(|| {
        let _ = slint::quit_event_loop();
    })
    .unwrap();
    slint::run_event_loop().unwrap();
    slint::platform::update_timers_and_animations();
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

/// A setting row's description, as a screen reader reads it.
fn description(ui: &Ui, row: &str) -> String {
    with_role(ui, row, AccessibleRole::Groupbox)
        .unwrap_or_else(|| panic!("the {row} row"))
        .accessible_description()
        .unwrap_or_default()
        .to_string()
}

/// A row's "More" link, by its name ("More about <row>", today's
/// `aria-label`).
fn more(row: &str) -> String {
    format!("More about {row}")
}

/// The "More" links still showing.
fn mores(ui: &Ui) -> usize {
    [CONTENT, OUTER, HOTKEYS]
        .iter()
        .filter(|row| with_role(ui, &more(row), AccessibleRole::Button).is_some())
        .count()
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
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    press(ui, Key::Tab);
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
}

fn developer_settings(state: &ShellState, on: bool) {
    state.apply(&CoreEvent::SettingsChanged(AppSettings {
        developer_settings_enabled: on,
        ..AppSettings::default()
    }));
}

const CONTENT: &str = "Content size (CSS px)";
const OUTER: &str = "Outer window (physical px)";
const HOTKEYS: &str = "Load my production defaults";
const CONTENT_SAYS: &str = "What the page layout sees.";
const CONTENT_MORE: &str = "What the page layout sees. window.innerWidth x innerHeight, the size CSS breakpoints respond to.";
const OUTER_SAYS: &str = "The whole window in physical pixels.";
const OUTER_MORE: &str = "The whole window in physical pixels. Including the frame.";
const HOTKEYS_SAYS: &str = "Use your real shortcuts in Scribe Dev.";
const HOTKEYS_MORE: &str = "Use your real shortcuts in Scribe Dev. Scribe Dev starts with Ctrl+Shift binds so it can run next to Scribe.";

const HOTKEYS_OFF: &str = "Started without --hotkeys: this copy takes no hotkeys.";
const UNREGISTERED_2: &str =
    "Saved your production binds, but 2 binds could not be registered. The Hotkeys page says why.";

fn loads(engine: &FixtureDeveloper) -> usize {
    engine
        .calls()
        .iter()
        .filter(|c| *c == "load production defaults")
        .count()
}

#[test]
fn the_developer_page_works_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let state = Arc::new(ShellState::new());
    let main = MainWindow::new(true, state.clone(), None);
    let engine = Arc::new(FixtureDeveloper::new(None));
    main.use_developer(engine.clone());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    // The bundled Inter with its own metrics, as the golden pictures draw
    // it: a paragraph's lines are counted from the font's ascent and
    // descent (the kit's `FlowText`), which the default Segoe UI metrics
    // get wrong for the font Linux falls back to.
    let fonts = UpdateFonts::new().expect("the fonts window is made");
    std::mem::forget(fonts);
    let t = ui.global::<Theme>();
    t.set_font_family("Inter".into());
    t.set_ascent(1984.0 / 2048.0);
    t.set_descent(494.0 / 2048.0);
    t.set_static_weights(false);
    ui.window().set_size(slint::LogicalSize::new(1120.0, 760.0));

    // ---- only while "Developer settings" is on ----
    main.navigate(Page::Developer);
    pump(&main);
    assert!(main.developer().is_none(), "not in the sidebar while off");
    assert!(engine.calls().is_empty());
    developer_settings(&state, true);
    pump(&main);
    main.navigate(Page::Developer);
    pump(&main);
    assert!(main.developer().is_some());
    assert_eq!(ui.get_page_title(), "Developer");
    assert_eq!(engine.calls(), ["flavor", "hotkeys enabled"]);

    // ---- the two cards and their rows ----
    for card in ["Window resolution", "Developer hotkeys"] {
        assert!(
            with_role(&ui, card, AccessibleRole::Groupbox).is_some(),
            "the {card} card"
        );
    }
    assert_eq!(description(&ui, CONTENT), CONTENT_SAYS);
    assert_eq!(description(&ui, OUTER), OUTER_SAYS);
    assert_eq!(description(&ui, HOTKEYS), HOTKEYS_SAYS);
    assert_eq!(mores(&ui), 3);
    assert!(says(
        &ui,
        "Resize the window to watch these update live. More developer diagnostics will land in this panel."
    ));

    // ---- the window's size, live ----
    assert!(says(&ui, "1120 x 760"), "the size at 100%");
    ui.window().set_size(slint::LogicalSize::new(1000.0, 700.0));
    pump(&main);
    assert!(says(&ui, "1000 x 700"), "a resize shows at once");
    assert!(!says(&ui, "1120 x 760"));
    ui.window()
        .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.5 });
    ui.window().set_size(slint::LogicalSize::new(1000.0, 700.0));
    pump(&main);
    assert!(says(&ui, "1000 x 700"), "CSS pixels at 150%");
    assert!(says(&ui, "1500 x 1050"), "device pixels at 150%");
    ui.window()
        .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
    ui.window().set_size(slint::LogicalSize::new(1120.0, 760.0));
    pump(&main);
    assert!(says(&ui, "1120 x 760"));
    assert!(!says(&ui, "1500 x 1050"));

    // ---- Load production defaults by mouse: busy, then today's line ----
    engine.hold();
    button(&ui, LOAD).mock_single_click(PointerEventButton::Left);
    pump_ui();
    let busy = button(&ui, "Loading...");
    assert_eq!(busy.accessible_enabled(), Some(false), "it waits");
    assert!(with_role(&ui, LOAD, AccessibleRole::Button).is_none());
    // A second press while it runs (straight to the page, past the
    // disabled button) asks nothing more.
    main.developer().unwrap().load_production_defaults();
    engine.release();
    pump(&main);
    assert_eq!(loads(&engine), 1);
    assert!(says(&ui, LOADED), "the success line");
    assert_eq!(button(&ui, LOAD).accessible_enabled(), Some(true));

    // ---- the keyboard, from the button the click focused ----
    // Shift+Tab walks back over the three "More" links in today's order;
    // Enter opens the first row's.
    shift_tab(&ui);
    shift_tab(&ui);
    shift_tab(&ui);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(
        description(&ui, CONTENT),
        CONTENT_MORE,
        "Enter opened Content size's"
    );
    assert_eq!(description(&ui, OUTER), OUTER_SAYS);
    assert_eq!(description(&ui, HOTKEYS), HOTKEYS_SAYS);
    assert_eq!(mores(&ui), 2);
    // From the button again: Shift+Tab twice is now Outer window's, and
    // Space opens it.
    button(&ui, LOAD).mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert_eq!(loads(&engine), 2);
    shift_tab(&ui);
    shift_tab(&ui);
    press(&ui, " ");
    pump(&main);
    assert_eq!(
        description(&ui, OUTER),
        OUTER_MORE,
        "Space opened Outer window's"
    );
    assert_eq!(description(&ui, HOTKEYS), HOTKEYS_SAYS);
    // Tab forward: the button's own row's "More", then the button; Space
    // loads, and a failure shows its words in the same line.
    button(&ui, LOAD).mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert_eq!(loads(&engine), 3);
    shift_tab(&ui);
    press(&ui, Key::Tab);
    engine.fail_next("The settings could not be saved.");
    press(&ui, " ");
    pump(&main);
    assert_eq!(loads(&engine), 4, "Space on the button loads");
    assert!(says(&ui, "The settings could not be saved."));
    assert!(!says(&ui, LOADED), "one line, the latest");
    assert_eq!(
        description(&ui, HOTKEYS),
        HOTKEYS_SAYS,
        "Tab passed the More"
    );
    // The last "More" by mouse.
    button(&ui, &more(HOTKEYS)).mock_single_click(PointerEventButton::Left);
    pump(&main);
    assert_eq!(description(&ui, HOTKEYS), HOTKEYS_MORE);
    assert_eq!(mores(&ui), 0);
    // A screen reader's default action loads too.
    button(&ui, LOAD).invoke_accessible_default_action();
    pump(&main);
    assert_eq!(loads(&engine), 5);
    assert!(says(&ui, LOADED));
    // Binds saved but not registered are not called loaded.
    engine.set_unregistered(2);
    button(&ui, LOAD).invoke_accessible_default_action();
    pump(&main);
    assert_eq!(loads(&engine), 6);
    assert!(says(&ui, UNREGISTERED_2));
    assert!(!says(&ui, LOADED));
    engine.set_unregistered(0);

    // ---- the page's state goes with the page ----
    main.navigate(Page::Home);
    pump(&main);
    assert!(main.developer().is_none());
    assert!(with_role(&ui, LOAD, AccessibleRole::Button).is_none());
    main.navigate(Page::Developer);
    pump(&main);
    assert!(!says(&ui, LOADED), "the line goes with the page");
    assert_eq!(mores(&ui), 3, "the More links come back");

    // ---- a stable build: no Developer hotkeys card ----
    main.navigate(Page::Home);
    pump(&main);
    engine.set_dev(false);
    main.navigate(Page::Developer);
    pump(&main);
    assert!(with_role(&ui, "Window resolution", AccessibleRole::Groupbox).is_some());
    assert!(with_role(&ui, "Developer hotkeys", AccessibleRole::Groupbox).is_none());
    assert!(with_role(&ui, LOAD, AccessibleRole::Button).is_none());
    assert_eq!(mores(&ui), 2);
    engine.set_dev(true);

    // ---- a copy without global hotkeys: says so, and never loads ----
    main.navigate(Page::Home);
    pump(&main);
    engine.set_hotkeys(false);
    main.navigate(Page::Developer);
    pump(&main);
    assert!(says(&ui, HOTKEYS_OFF));
    let off = button(&ui, LOAD);
    assert_eq!(off.accessible_enabled(), Some(false));
    off.invoke_accessible_default_action();
    main.developer().unwrap().load_production_defaults();
    pump(&main);
    assert_eq!(loads(&engine), 6, "no load without hotkeys");
    assert!(!says(&ui, LOADED));
    main.navigate(Page::Home);
    pump(&main);
    engine.set_hotkeys(true);
    main.navigate(Page::Developer);
    pump(&main);
    assert!(!says(&ui, HOTKEYS_OFF));
    assert_eq!(button(&ui, LOAD).accessible_enabled(), Some(true));

    // ---- Developer settings turned off while the page shows: Home ----
    developer_settings(&state, false);
    pump(&main);
    assert_eq!(ui.get_page_title(), "Home");
    assert!(main.developer().is_none());

    // ---- closing the window drops the page ----
    developer_settings(&state, true);
    pump(&main);
    main.navigate(Page::Developer);
    pump(&main);
    assert!(main.developer().is_some());
    main.close();
    pump(&main);
    assert!(!main.is_open());
    assert!(main.developer().is_none());
}
