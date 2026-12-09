//! The full-window update screen in the main window keeps the keyboard and
//! lets Tab and Shift+Tab walk its stops: the notes box (while it scrolls),
//! each link in the release notes, round again at either end, and never
//! the page behind it (General, whose Updates card shows the same notes
//! with the same links and has buttons of its own). On Slint's headless
//! platform; one test, so the testing backend is set up on one thread only.

use std::sync::Arc;
use std::time::Duration;

use i_slint_backend_testing::ElementHandle;
use scribe_core::events::CoreEvent;
use scribe_core::updates::{UpdateActivity, UpdateSnapshot};
use scribe_native::{
    nav::Page,
    state::ShellState,
    update_view::{
        UpdateScreens,
        fixtures::{self, FixtureEngine},
    },
    window::MainWindow,
};
use slint::ComponentHandle;
use slint::platform::{Key, WindowEvent};

type Ui = scribe_native::ui::ScribeWindow;

const RELEASES: &str = "https://github.com/n8watkins/scribe/releases";
const README: &str = "https://github.com/n8watkins/scribe/blob/main/README.md";

/// A key down and up, then what the key queued.
fn press(ui: &Ui, text: impl Into<slint::SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

/// An automatic install downloading, `percent` done, with `notes` on its
/// screen.
fn installing_at(notes: &str, percent: f64) -> UpdateSnapshot {
    let mut snapshot = fixtures::offering(fixtures::NEWER, Some(notes));
    snapshot.activity = UpdateActivity::Downloading {
        version: Some(fixtures::NEWER.to_string()),
        percent: Some(percent),
        automatic: true,
    };
    snapshot
}

fn installing(notes: &str) -> UpdateSnapshot {
    installing_at(notes, 42.0)
}

/// Builds what the window shows, as drawing it after each change does: the
/// headless window is never drawn, and Slint builds an element (the
/// screen, its lines and links) only when the tree is next visited, which
/// a search of the tree does.
fn build(ui: &Ui) {
    let _ = ElementHandle::find_by_accessible_label(ui, "").count();
}

/// Every command the engine heard, once the threads the screens start
/// for them have run.
fn calls(engine: &FixtureEngine) -> Vec<String> {
    std::thread::sleep(Duration::from_millis(60));
    engine.calls()
}

/// The engine heard `what` since the last look (`seen`), and nothing else;
/// an empty `what`: nothing at all.
#[track_caller]
fn heard(engine: &FixtureEngine, seen: &mut usize, what: &str) {
    let all = calls(engine);
    let new = all[*seen..].to_vec();
    *seen = all.len();
    let expected: Vec<String> = [what]
        .into_iter()
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    assert_eq!(new, expected, "after a key that should do {what:?}");
}

#[test]
fn tab_walks_the_full_window_screen_and_stays_inside_it() {
    i_slint_backend_testing::init_no_event_loop();

    let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
    main.open_without_focus().unwrap();
    let ui = main.window().expect("the window is open");
    let engine = Arc::new(FixtureEngine::new(None));
    let screens = UpdateScreens::new(engine.clone());
    main.attach_updates(screens.clone());
    // General behind the screen: its Updates card has Install, Check for
    // updates and the same links, so a Tab that left the screen would show.
    main.navigate(Page::General);
    slint::platform::update_timers_and_animations();
    let offer = |snapshot: UpdateSnapshot| {
        engine.set_snapshot(snapshot.clone());
        screens.on_event(&CoreEvent::UpdateState(snapshot));
        slint::platform::update_timers_and_animations();
        build(&ui);
    };
    let mut seen = 0;

    // ---- notes that scroll, with two links: the box, then each link ----
    offer(installing(fixtures::RICH_NOTES));
    assert_eq!(ui.get_page_title(), "General", "the screen is over General");
    press(&ui, Key::Tab); // the notes box
    press(&ui, Key::Return);
    heard(&engine, &mut seen, "");
    press(&ui, Key::Tab); // "release page"
    press(&ui, Key::Return);
    heard(&engine, &mut seen, &format!("open {RELEASES}"));
    // The download moves on: the notes are the same, so the link keeps
    // the keyboard and the walk goes on from it.
    offer(installing_at(fixtures::RICH_NOTES, 43.0));
    press(&ui, Key::Return);
    heard(&engine, &mut seen, &format!("open {RELEASES}"));
    press(&ui, Key::Tab); // "GitHub"
    press(&ui, " ");
    heard(&engine, &mut seen, &format!("open {README}"));
    // Round again: the box, then the first link.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    heard(&engine, &mut seen, "");
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    heard(&engine, &mut seen, &format!("open {RELEASES}"));
    // Back: the box, then round to the last link.
    press(&ui, Key::Backtab);
    press(&ui, Key::Return);
    heard(&engine, &mut seen, "");
    press(&ui, Key::Backtab);
    press(&ui, Key::Return);
    heard(&engine, &mut seen, &format!("open {README}"));
    press(&ui, Key::Backtab);
    press(&ui, Key::Return);
    heard(&engine, &mut seen, &format!("open {RELEASES}"));
    // Many Tabs either way never reach the page behind.
    for _ in 0..7 {
        press(&ui, Key::Tab);
    }
    for _ in 0..11 {
        press(&ui, Key::Backtab);
    }
    press(&ui, Key::Escape);
    assert!(
        calls(&engine)
            .iter()
            .all(|c| !matches!(c.as_str(), "install" | "check")),
        "Tab never reached the Updates card behind the screen: {:?}",
        engine.calls()
    );
    assert_eq!(ui.get_page_title(), "General");

    // ---- one link in notes that do not scroll: the link is the one stop ----
    offer(installing(&format!(
        "See the [release page]({RELEASES}) for the details."
    )));
    seen = engine.calls().len();
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    heard(&engine, &mut seen, &format!("open {RELEASES}"));
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    heard(&engine, &mut seen, &format!("open {RELEASES}"));
    press(&ui, Key::Backtab);
    press(&ui, " ");
    heard(&engine, &mut seen, &format!("open {RELEASES}"));

    // ---- a fresh screen: Shift+Tab first goes to the last stop ----
    offer(fixtures::engine_state("idle").expect("idle"));
    offer(installing(fixtures::RICH_NOTES));
    seen = engine.calls().len();
    press(&ui, Key::Backtab);
    press(&ui, Key::Return);
    heard(&engine, &mut seen, &format!("open {README}"));

    // ---- no stop at all (no notes): Tab and Shift+Tab stay put ----
    let mut bare = installing(fixtures::SHORT_NOTES);
    if let Some(available) = bare.available.as_mut() {
        available.notes = None;
    }
    offer(bare);
    seen = engine.calls().len();
    for key in [Key::Tab, Key::Backtab, Key::Tab] {
        press(&ui, key);
        press(&ui, Key::Return);
        press(&ui, " ");
    }
    heard(&engine, &mut seen, "");
    assert_eq!(ui.get_page_title(), "General");
}
