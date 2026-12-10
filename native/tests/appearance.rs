//! The Appearance page in the main window on Slint's headless platform, on
//! the fixture engine (which announces its saves through the shell's state,
//! as the real engine's host does): every control by mouse and by keyboard
//! reaches the engine with the right setting, a theme picked repaints the
//! whole window through the settings event, Custom opens its five colors, a
//! code typed in a color's palette is saved once it is a color, a swatch is
//! saved at once, the window size presets resize the window and save, Keep
//! the current size saves the size the window has, a refused save puts the
//! old value back and shows the error line with Refresh, and the page's
//! state goes when the page closes. One test, so the testing backend is set
//! up once.

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_core::{error::CommandError, settings::AppSettings};
use scribe_native::{
    nav::Page,
    pages::appearance::{
        engine::{AppearanceEngine, AppearanceSettings, Change},
        fixtures::FixtureAppearance,
        model::AppearanceModel,
    },
    state::ShellState,
    ui::{Theme, ThemeName},
    window::MainWindow,
};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
type Ui = scribe_native::ui::ScribeWindow;

/// Lets the page's engine thread finish, then runs what it queued for the
/// interface thread, as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..4 {
        if let Some(page) = main.appearance() {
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

/// Pumps until `done` holds and the page has no save running, at most 20
/// times. A window size save is queued by a resize or by a preset's timer
/// at the end of a pump, so it can still be running on the engine thread
/// when `done` first holds (the engine has heard the size, but the card has
/// not had its answer and its reload); a test waits for the card's answer,
/// not for a number of pumps.
fn pump_until(main: &MainWindow, what: &str, done: impl Fn() -> bool) {
    for _ in 0..20 {
        pump(main);
        if done() && main.appearance().is_some_and(|page| idle(&page.model())) {
            return;
        }
    }
    panic!("gave up waiting for {what}");
}

/// No save of the page is running: no settings save (`saving`) and no
/// window size save (`window_job`, which ends when its answer is shown).
fn idle(model: &AppearanceModel) -> bool {
    model.saving == 0 && model.window_job.is_none()
}

/// The fixture engine, stopping once after a read of the settings when
/// asked to: a read that is older than another window's save.
struct ReadPaused {
    inner: Arc<FixtureAppearance>,
    after_read: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
}

impl ReadPaused {
    /// Stops the next read once it has read: the first channel says it
    /// stopped, the second lets it go on.
    fn pause(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (stopped, stop) = mpsc::channel();
        let (go, wait) = mpsc::channel();
        *self.after_read.lock().unwrap() = Some((stopped, wait));
        (stop, go)
    }
}

impl AppearanceEngine for ReadPaused {
    fn settings(&self) -> Result<AppearanceSettings, CommandError> {
        let read = self.inner.settings();
        let held = self.after_read.lock().unwrap().take();
        if let Some((stopped, go)) = held {
            let _ = stopped.send(());
            let _ = go.recv_timeout(Duration::from_secs(10));
        }
        read
    }
    fn change(&self, change: &Change) -> Result<AppearanceSettings, CommandError> {
        self.inner.change(change)
    }
    fn save_window_size(&self, size: (u32, u32)) -> Result<(), CommandError> {
        self.inner.save_window_size(size)
    }
}

fn with_role(ui: &Ui, label: &str, role: AccessibleRole) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label).find(|e| e.accessible_role() == Some(role))
}

fn radio(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::RadioButton).unwrap_or_else(|| panic!("the {label} radio"))
}

fn button_opt(ui: &Ui, label: &str) -> Option<ElementHandle> {
    with_role(ui, label, AccessibleRole::Button)
}

fn button(ui: &Ui, label: &str) -> ElementHandle {
    with_role(ui, label, AccessibleRole::Button).unwrap_or_else(|| panic!("the {label} button"))
}

fn says(ui: &Ui, text: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, text)
        .any(|e| e.accessible_role() == Some(AccessibleRole::Text))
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

fn typed(ui: &Ui, text: &str) {
    for c in text.chars() {
        press(ui, c.to_string());
    }
}

fn hint(ui: &Ui) -> String {
    ElementHandle::find_by_element_type_name(ui, "Hint")
        .filter_map(|e| e.accessible_label())
        .find(|l| l.starts_with("The size Scribe opens at."))
        .map(|l| l.to_string())
        .unwrap_or_default()
}

#[test]
fn the_appearance_page_works_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let state = Arc::new(ShellState::new());
    let main = MainWindow::new(true, state.clone(), None);
    let emit = state.clone();
    let engine = Arc::new(FixtureAppearance::new(None).with_emit(move |e| emit.apply(e)));
    let paused = Arc::new(ReadPaused {
        inner: engine.clone(),
        after_read: Mutex::new(None),
    });
    main.use_appearance(paused.clone());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    ui.window().set_size(slint::LogicalSize::new(1120.0, 760.0));
    assert!(main.appearance().is_none(), "no page state before it opens");
    main.navigate(Page::Appearance);
    pump(&main);
    assert!(main.appearance().is_some());
    assert_eq!(ui.get_page_title(), "Appearance");
    assert!(engine.calls().contains(&"settings".to_string()));

    // ---- the three cards ----
    for card in ["Color theme", "Pill colors", "Window size"] {
        assert!(
            with_role(&ui, card, AccessibleRole::Groupbox).is_some(),
            "the {card} card"
        );
    }
    for name in [
        "Midnight", "Ocean", "Slate", "Emerald", "Violet", "Pewter", "Custom",
    ] {
        let card = radio(&ui, name);
        assert_eq!(
            card.accessible_checked(),
            Some(name == "Midnight"),
            "{name}"
        );
    }
    assert!(says(
        &ui,
        "For this window. The floating pill has its own colors below."
    ));

    // ---- a theme by mouse: saved, and the whole window repaints ----
    click(&radio(&ui, "Pewter"));
    pump(&main);
    assert_eq!(engine.stored().theme, "daylight");
    assert_eq!(radio(&ui, "Pewter").accessible_checked(), Some(true));
    assert_eq!(radio(&ui, "Midnight").accessible_checked(), Some(false));
    assert_eq!(
        ui.global::<Theme>().get_name(),
        ThemeName::Daylight,
        "the window follows the settings event"
    );

    // ---- a theme by keyboard: Shift+Tab from Pewter is Violet; Space ----
    shift_tab(&ui);
    press(&ui, " ");
    pump(&main);
    assert_eq!(engine.stored().theme, "violet");
    assert_eq!(ui.global::<Theme>().get_name(), ThemeName::Violet);
    // Enter on the next one back.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(engine.stored().theme, "daylight");

    // ---- Custom opens its five colors ----
    assert!(with_role(&ui, "Background color", AccessibleRole::Groupbox).is_none());
    click(&radio(&ui, "Custom"));
    pump(&main);
    assert_eq!(engine.stored().theme, "custom");
    assert_eq!(ui.global::<Theme>().get_name(), ThemeName::Custom);
    assert!(says(
        &ui,
        "Pick a background, surface, accent, text, and muted-text color. The rest of the palette (borders, secondary text, glows) is derived to match."
    ));
    for field in ["Background", "Surface", "Accent", "Text", "Muted text"] {
        assert!(
            with_role(&ui, &format!("{field} color"), AccessibleRole::Groupbox).is_some(),
            "the {field} field"
        );
    }

    // The palette by mouse: its code field takes the keyboard, the code
    // selected, and Escape closes it, the swatch keeping the focus.
    let code_field = |ui: &Ui| with_role(ui, "Background color", AccessibleRole::TextInput);
    click(&button(&ui, "Background color: choose a color"));
    pump(&main);
    assert!(code_field(&ui).is_some(), "the palette opened");
    // A code half typed goes with the palette: the code beside the color
    // stays the stored one, and the palette opens on it again.
    let data = ui.global::<scribe_native::ui::AppearanceData>();
    let stored = engine.stored().custom_theme.background;
    typed(&ui, "#ab");
    pump(&main);
    assert_eq!(data.get_background_hex(), "#ab");
    assert_eq!(data.get_background_code(), stored.as_str());
    press(&ui, Key::Escape);
    pump(&main);
    assert!(code_field(&ui).is_none(), "Escape closed the palette");
    assert_eq!(data.get_background_hex(), stored.as_str(), "the draft went");
    assert_eq!(data.get_background_code(), stored.as_str());
    assert!(!data.get_background_invalid());
    // By keyboard: Enter on the swatch opens it again; a code typed over the
    // old one is saved once it is a color; Enter closes it.
    press(&ui, Key::Return);
    pump(&main);
    assert!(code_field(&ui).is_some(), "Enter opened the palette");
    typed(&ui, "#1a2b3");
    pump(&main);
    assert_ne!(
        engine.stored().custom_theme.background,
        "#1a2b3",
        "half a code is not saved"
    );
    typed(&ui, "C");
    pump(&main);
    assert_eq!(engine.stored().custom_theme.background, "#1a2b3c");
    assert!(
        engine
            .calls()
            .iter()
            .any(|c| c.starts_with("set customTheme=#1a2b3c "))
    );
    press(&ui, Key::Return);
    pump(&main);
    assert!(
        with_role(&ui, "Background color", AccessibleRole::TextInput).is_none(),
        "Enter closed the palette"
    );
    assert_eq!(
        ui.global::<Theme>().get_custom().background,
        slint::Color::from_rgb_u8(0x1a, 0x2b, 0x3c),
        "the window took the new color"
    );

    // ---- a pill color by mouse: a swatch of the palette ----
    click(&button(&ui, "Pill color: choose a color"));
    pump(&main);
    // Every swatch is a button named by its code.
    for name in ["#fbbf24", "#38bdf8", "#000000"] {
        assert!(button_opt(&ui, name).is_some(), "the {name} swatch");
    }
    click(&button(&ui, "#38bdf8"));
    pump(&main);
    assert_eq!(engine.stored().pill_color_normal, "#38bdf8");
    assert!(
        engine
            .calls()
            .contains(&"set pillColorNormal=#38bdf8".to_string())
    );
    assert!(button_opt(&ui, "#38bdf8").is_none(), "the palette closed");

    // ---- a swatch by keyboard: Enter opens, Tab from the code field
    // reaches the swatches in order, Space or Enter picks one ----
    press(&ui, Key::Return);
    pump(&main);
    assert!(
        button_opt(&ui, "#000000").is_some(),
        "Enter opened the palette"
    );
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, " ");
    pump(&main);
    assert_eq!(engine.stored().pill_color_normal, "#fb923c");
    assert!(
        button_opt(&ui, "#000000").is_none(),
        "Space closed the palette"
    );
    // Escape on a swatch closes the palette without picking.
    press(&ui, Key::Return);
    pump(&main);
    press(&ui, Key::Tab);
    press(&ui, Key::Escape);
    pump(&main);
    assert!(button_opt(&ui, "#000000").is_none(), "Escape closed it");
    assert_eq!(engine.stored().pill_color_normal, "#fb923c");
    press(&ui, Key::Return);
    pump(&main);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump(&main);
    assert_eq!(engine.stored().pill_color_normal, "#fbbf24");
    // A screen reader's default action picks one too.
    click(&button(&ui, "Pill color: choose a color"));
    pump(&main);
    button(&ui, "#0b0e14").invoke_accessible_default_action();
    pump(&main);
    assert_eq!(engine.stored().pill_color_normal, "#0b0e14");

    // ---- a refused save: the value goes back, the error line says why ----
    engine.fail_next("The settings could not be saved.");
    click(&radio(&ui, "Ocean"));
    pump(&main);
    assert_eq!(engine.stored().theme, "custom");
    assert_eq!(radio(&ui, "Custom").accessible_checked(), Some(true));
    assert!(says(&ui, "The settings could not be saved."));
    let reads = |e: &FixtureAppearance| e.calls().iter().filter(|c| *c == "settings").count();
    let before = reads(&engine);
    click(&button(&ui, "Refresh"));
    pump(&main);
    assert_eq!(
        reads(&engine),
        before + 1,
        "Refresh reads the settings again"
    );
    click(&radio(&ui, "Midnight"));
    pump(&main);
    assert!(
        !says(&ui, "The settings could not be saved."),
        "the next save clears it"
    );

    // ---- window size ----
    assert_eq!(hint(&ui), "The size Scribe opens at. Now 1120 x 760.");
    assert_eq!(
        radio(&ui, "Standard 1120 x 760").accessible_checked(),
        Some(true)
    );
    assert_eq!(
        button(&ui, "Keep the current size").accessible_enabled(),
        Some(false),
        "nothing to keep at a preset"
    );
    // A preset by mouse: the window takes it and it is saved.
    click(&radio(&ui, "Large 1320 x 880"));
    pump_until(&main, "Large to be saved", || {
        engine.calls().contains(&"window-size 1320x880".to_string())
    });
    let size = ui.window().size().to_logical(ui.window().scale_factor());
    assert_eq!((size.width, size.height), (1320.0, 880.0));
    assert_eq!(hint(&ui), "The size Scribe opens at. Now 1320 x 880.");
    assert_eq!(
        radio(&ui, "Large 1320 x 880").accessible_checked(),
        Some(true)
    );
    let stored = engine.stored();
    assert_eq!(
        (
            stored.window_width,
            stored.window_height,
            stored.window_size_logical
        ),
        (Some(1320), Some(880), true)
    );
    // A preset by keyboard: Shift+Tab from Large is Standard; Space.
    shift_tab(&ui);
    press(&ui, " ");
    pump_until(&main, "Standard to be saved", || {
        engine.calls().contains(&"window-size 1120x760".to_string())
    });
    // A size of the user's own: Keep the current size, by keyboard.
    ui.window().set_size(slint::LogicalSize::new(1000.0, 700.0));
    pump(&main);
    assert_eq!(hint(&ui), "The size Scribe opens at. Now 1000 x 700.");
    let keep = button(&ui, "Keep the current size");
    assert_eq!(keep.accessible_enabled(), Some(true));
    // From Standard: Large, then the button.
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    pump_until(&main, "the current size to be saved", || {
        engine.calls().contains(&"window-size 1000x700".to_string())
    });
    // A refused one: the card's own error line, with Refresh.
    engine.fail_next("Could not read the window size.");
    click(&button(&ui, "Keep the current size"));
    pump_until(&main, "the refusal to show", || {
        says(&ui, "Could not read the window size.")
    });

    // A preset the window is already at sends no resize: its size is saved
    // when the wait is over. (A preset Windows cannot give in full is the
    // unit test `the_controller_saves_the_size_a_clamped_window_got`: this
    // headless window always takes the size it is asked for.)
    ui.window().set_size(slint::LogicalSize::new(960.0, 660.0));
    pump(&main);
    let compact = |e: &FixtureAppearance| {
        e.calls()
            .iter()
            .filter(|c| *c == "window-size 960x660")
            .count()
    };
    let before = compact(&engine);
    // ---- another window's change moves the page, even when it lands
    // while the preset's save is still out ----
    // The card reads the settings again once the size is saved (today's
    // card refreshes). Here that read is made, then another window saves
    // Emerald before the read's answer reaches the page: the older read
    // must not undo Emerald, as it did when this test failed now and then
    // (a real user with two windows would have seen the old theme marked).
    let (stopped, go) = paused.pause();
    click(&radio(&ui, "Compact 960 x 660"));
    // The preset's wait runs out (400 ms) and its save starts; no pump, as
    // the page's thread stops in the read.
    for _ in 0..10 {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
        slint::platform::update_timers_and_animations();
    }
    stopped
        .recv_timeout(Duration::from_secs(20))
        .expect("the size was saved and the settings read");
    assert_eq!(compact(&engine), before + 1);
    engine.save_elsewhere(AppSettings {
        theme: "emerald".into(),
        ..engine.stored()
    });
    go.send(()).unwrap();
    pump_until(&main, "the preset's save to be answered", || true);
    assert_eq!(compact(&engine), before + 1);
    assert_eq!(engine.stored().theme, "emerald");
    assert_eq!(radio(&ui, "Emerald").accessible_checked(), Some(true));
    assert_eq!(radio(&ui, "Midnight").accessible_checked(), Some(false));
    assert_eq!(ui.global::<Theme>().get_name(), ThemeName::Emerald);

    // ---- the page's state goes with the page ----
    main.navigate(Page::Home);
    pump(&main);
    assert!(main.appearance().is_none());
    assert!(with_role(&ui, "Midnight", AccessibleRole::RadioButton).is_none());
    main.navigate(Page::Appearance);
    pump(&main);
    assert!(main.appearance().is_some());
    main.close();
    pump(&main);
    assert!(!main.is_open());
    assert!(main.appearance().is_none());
}
