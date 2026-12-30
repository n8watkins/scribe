//! The Stats page in the main window on Slint's headless platform, on the
//! fixture engine (invented numbers): every card and number as a screen
//! reader hears it, the days chosen in the title bar, the map by keyboard,
//! a dictation counted while the page is open, the stats turned off (with
//! the days before, and with nothing) and on again, a new user, a failed
//! read, and the page's state going when it closes. One test, so the testing
//! backend is set up once.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use scribe_core::app_state::{AppStateSnapshot, AppStatus};
use scribe_core::events::CoreEvent;
use scribe_core::usage_stats::Kind;
use scribe_native::{
    nav::Page,
    pages::stats::{
        fixtures::{FixtureStats, Scene},
        model::{Numbers, Range, View},
    },
    state::ShellState,
    ui::StatsData,
    window::MainWindow,
};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Model};

type Ui = scribe_native::ui::ScribeWindow;

/// Lets the page's engine thread finish, then runs what it queued for the
/// interface thread, as the event loop would.
fn pump(main: &MainWindow) {
    for _ in 0..3 {
        if let Some(page) = main.stats() {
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

fn card(ui: &Ui, name: &str) -> bool {
    with_role(ui, name, AccessibleRole::Groupbox).is_some()
}

fn says(ui: &Ui, text: &str) -> bool {
    with_role(ui, text, AccessibleRole::Text).is_some()
}

fn act(ui: &Ui, label: &str, role: AccessibleRole) {
    with_role(ui, label, role)
        .unwrap_or_else(|| panic!("{label}"))
        .invoke_accessible_default_action();
}

fn press(ui: &Ui, key: Key) {
    let text: slint::SharedString = key.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

fn map(ui: &Ui) -> Option<ElementHandle> {
    with_role(ui, "Words by day", AccessibleRole::Slider)
}

/// The day the map stands on, as it is read out.
fn day(ui: &Ui) -> String {
    let value = map(ui).expect("the map").accessible_value();
    value.unwrap_or_default().to_string()
}

fn numbers(main: &MainWindow) -> Numbers {
    match main.stats().unwrap().model().view() {
        Some(View::Numbers { numbers, .. }) => *numbers,
        other => panic!("{other:?}"),
    }
}

/// The page closed and opened again on `scene`.
fn reopened(main: &MainWindow, engine: &FixtureStats, scene: Scene) {
    main.navigate(Page::About);
    pump(main);
    engine.set_scene(scene);
    main.navigate(Page::Stats);
    pump(main);
}

/// Every number the page shows is said, with its name.
fn says_all(ui: &Ui, numbers: &Numbers) {
    for tile in &numbers.tiles {
        let unit = if tile.unit.is_empty() {
            String::new()
        } else {
            format!(" {}", tile.unit)
        };
        let words = format!("{}: {}{unit}", tile.label, tile.value);
        assert!(says(ui, &words), "{words}");
    }
    for bar in numbers.apps.iter().chain(&numbers.sent) {
        let words = format!("{}: {}", bar.label, bar.percent);
        assert!(says(ui, &words), "{words}");
    }
    for row in numbers.counts.iter().chain(&numbers.records) {
        let words = format!("{}: {}", row.label, row.value);
        assert!(says(ui, &words), "{words}");
    }
    for fix in numbers.fixes.iter().filter(|fix| !fix.to.is_empty()) {
        let words = format!("{} to {}: {}", fix.from, fix.to, fix.times);
        assert!(says(ui, &words), "{words}");
    }
    assert!(says(ui, &numbers.busiest_text), "{}", numbers.busiest_text);
}

#[test]
fn the_stats_page_works_on_the_fixture_engine() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
    let engine = Arc::new(FixtureStats::new(None));
    main.use_stats(engine.clone());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();
    ui.window().set_size(slint::LogicalSize::new(1120.0, 900.0));
    assert!(main.stats().is_none(), "no page state before it opens");
    assert!(engine.calls().is_empty(), "and nothing read");
    main.navigate(Page::Stats);
    pump(&main);
    assert_eq!(ui.get_page_title(), "Stats");
    assert_eq!(engine.calls(), ["read"]);

    // ---- a year of numbers, all of it said ----
    for name in [
        "Words by day",
        "Where you paste",
        "What you send",
        "When you talk",
        "Words Scribe fixes for you",
        "Your records",
    ] {
        assert!(card(&ui, name), "the {name} card");
    }
    let year = numbers(&main);
    says_all(&ui, &year);

    // ---- the map by keyboard: the page's last stop is the window's, so
    // Shift+Tab goes to it first while nothing else has the focus ----
    let cells = year.map.cells;
    let back = |days: usize| cells[cells.len() - 1 - days].text.clone();
    assert_eq!(day(&ui), back(0), "today first");
    let shift: slint::SharedString = Key::Shift.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    press(&ui, Key::Tab);
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: shift });
    for (key, days, what) in [
        (Key::UpArrow, 1, "Up: yesterday"),
        (Key::LeftArrow, 8, "Left: a week before it"),
        (Key::LeftArrow, 15, "Left again"),
        (Key::DownArrow, 14, "Down: the day after"),
        (Key::RightArrow, 7, "Right: a week on"),
        (Key::RightArrow, 0, "Right: today"),
        (Key::RightArrow, 0, "no day after it"),
        (Key::Home, cells.len() - 1, "Home: the first"),
        (Key::UpArrow, cells.len() - 1, "none before it"),
        (Key::End, 0, "End: today"),
    ] {
        press(&ui, key);
        assert_eq!(day(&ui), back(days), "{what}");
    }

    // ---- the days chosen in the title bar ----
    for range in Range::ALL {
        let tab = with_role(&ui, range.label(), AccessibleRole::Tab)
            .unwrap_or_else(|| panic!("{}", range.label()));
        assert_eq!(
            tab.accessible_item_selected(),
            Some(range == Range::Year),
            "{} at first",
            range.label()
        );
    }
    act(&ui, "7 days", AccessibleRole::Tab);
    pump(&main);
    assert_eq!(main.stats().unwrap().model().range, Range::Week);
    let week = numbers(&main);
    assert_ne!(week.tiles, year.tiles);
    says_all(&ui, &week);
    act(&ui, "Year", AccessibleRole::Tab);
    pump(&main);
    assert_eq!(engine.calls().len(), 1, "a range needs no read");

    // ---- a dictation while the page is open is counted ----
    engine.edit(|read| {
        let today = read.today;
        for total in &mut read.stats.totals {
            if total.day == today && total.kind == Kind::Words {
                total.amount += 1_000;
            }
        }
    });
    main.stats()
        .unwrap()
        .on_event(&CoreEvent::AppState(AppStateSnapshot {
            status: AppStatus::Idle,
            error: None,
            updated_at: chrono::Utc::now(),
        }));
    // The page reads a moment after the event, on the real clock.
    for _ in 0..100 {
        pump(&main);
        if day(&ui) != back(0) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_ne!(day(&ui), back(0), "today has more words");
    assert_eq!(day(&ui), numbers(&main).map.cells.last().unwrap().text);

    // ---- a later read fails: the numbers stay, and it is said ----
    engine.fail_next("The database is locked.");
    main.stats().unwrap().refresh();
    pump(&main);
    assert!(map(&ui).is_some());
    let error = ui.global::<StatsData>().get_error();
    assert!(error.contains("locked"), "{error}");
    act(&ui, "Refresh", AccessibleRole::Button);
    pump(&main);
    assert_eq!(ui.global::<StatsData>().get_error(), "");

    // ---- turned off, with the days from before ----
    reopened(&main, &engine, Scene::Off);
    assert!(says(
        &ui,
        "Usage stats are off. These are the days from before."
    ));
    assert!(card(&ui, "Where you paste"));
    act(&ui, "Turn on", AccessibleRole::Button);
    pump(&main);
    assert!(engine.calls().contains(&"turn-on".to_string()));
    assert!(with_role(&ui, "Turn on", AccessibleRole::Button).is_none());
    assert!(card(&ui, "Where you paste"));

    // ---- turned off with nothing kept, then on: nothing dictated yet ----
    reopened(&main, &engine, Scene::OffEmpty);
    assert!(card(&ui, "Usage stats are off"));
    assert!(says(
        &ui,
        "Turn them on to see how much you dictate, when and where. They stay on this PC and are never sent anywhere."
    ));
    assert!(map(&ui).is_none() && !card(&ui, "Your records"));
    act(&ui, "Turn on", AccessibleRole::Button);
    pump(&main);
    assert!(card(&ui, "Your numbers start with your first dictation"));
    assert!(with_role(&ui, "Turn on", AccessibleRole::Button).is_none());

    // ---- days from History say from when the apps are known ----
    reopened(&main, &engine, Scene::Before);
    assert!(says(&ui, "from Dec 24"));

    // ---- the first read fails ----
    main.navigate(Page::About);
    pump(&main);
    engine.fail_next("The database is locked.");
    main.navigate(Page::Stats);
    pump(&main);
    assert!(map(&ui).is_none());
    act(&ui, "Refresh", AccessibleRole::Button);
    pump(&main);
    assert!(map(&ui).is_some());

    // ---- closed, nothing of it stays ----
    main.navigate(Page::About);
    pump(&main);
    assert!(main.stats().is_none());
    let data = ui.global::<StatsData>();
    assert_eq!(data.get_days().row_count(), 0);
    assert_eq!(data.get_apps().row_count(), 0);
    assert_eq!(data.get_fixes().row_count(), 0);
    let calls = engine.calls().len();
    slint::platform::update_timers_and_animations();
    assert_eq!(engine.calls().len(), calls);
}
