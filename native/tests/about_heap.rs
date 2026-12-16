//! What About's Release notes hold while they are shown, headless: the
//! Rust heap (the shell's own count, `heap::Counting`, which the binary
//! installs too) with the window on App details and then on Release notes,
//! drawn by Slint's software renderer in the bundled Inter at 1120 x 760, on
//! the bundled changelog. The list builds only the releases in view; what
//! they hold is the notes' elements, one per word (`ui/update/flow.slint`),
//! nearly all of it Slint's bindings and their dependencies and each drawn
//! run's shaped text. So it is judged by the word: how many words the
//! releases in view have depends on the changelog (one long release can
//! fill the list on its own), what each word costs does not. Before the
//! notes worked out each run's style once per line (2026-12-12) the three
//! releases in view held 5.95 MB here; on Windows the About proof's figure
//! (`scripts/about.ps1`, M memory) is the one judged against the standard
//! limits.

use std::cell::{Cell as StdCell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use scribe_native::heap::{Counting, live_bytes};
use scribe_native::nav::Page;
use scribe_native::pages::about::{fixtures::FixtureAbout, model::Tab, show};
use scribe_native::state::ShellState;
use scribe_native::ui::{AboutData, Theme};
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, Model, PhysicalSize, PlatformError, Rgb8Pixel};

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// At most this much more Rust heap with Release notes shown than on App
/// details, for each word of the releases built: 15.13 KB on the 440 words
/// of 0.21.0 (2026-12-16), which alone fills the list; 18.48 KB before
/// the runs were measured without keeping their shaped glyphs
/// (`NoteRunView`'s `measure`). The three shorter releases in view before
/// 0.21.0 held 3.61 MB against the 4.5 MB this test allowed then.
const WORD_KB: f64 = 17.0;

/// And this much for the list itself and each release's heading, whatever
/// its words.
const LIST_MB: f64 = 0.5;

struct Headless {
    windows: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>,
    clock: Rc<StdCell<Duration>>,
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        self.windows.borrow_mut().push(window.clone());
        Ok(window)
    }

    fn duration_since_start(&self) -> Duration {
        self.clock.get()
    }
}

fn render(window: &MinimalSoftwareWindow, (width, height): (u32, u32)) {
    let mut pixels = vec![Rgb8Pixel::new(0, 0, 0); (width * height) as usize];
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
}

fn mb(bytes: usize) -> f64 {
    (bytes as f64 / 1024.0 / 1024.0 * 100.0).round() / 100.0
}

#[test]
fn release_notes_hold_only_what_is_shown_and_little_of_it() {
    let windows: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>> = Rc::default();
    let clock: Rc<StdCell<Duration>> = Rc::default();
    slint::platform::set_platform(Box::new(Headless {
        windows: windows.clone(),
        clock: clock.clone(),
    }))
    .expect("the headless platform is set once");
    let fonts = UpdateFonts::new().expect("the fonts window is made");
    std::mem::forget(fonts);
    windows.borrow_mut().clear();
    let advance = |by: Duration| {
        clock.set(clock.get() + by);
        slint::platform::update_timers_and_animations();
    };
    let size = (1120u32, 760u32);

    let main = MainWindow::new(false, Arc::new(ShellState::new()), None);
    main.use_about(Arc::new(FixtureAbout::new(None)));
    main.open_without_focus().unwrap();
    let window = windows.borrow_mut().pop().expect("the window's adapter");
    let ui = main.window().unwrap();
    let t = ui.global::<Theme>();
    t.set_font_family("Inter".into());
    t.set_mono_family("DejaVu Sans Mono".into());
    window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
    window.set_size(PhysicalSize::new(size.0, size.1));
    main.navigate(Page::About);
    let page = main.about().expect("the page opened");
    let settle = || {
        page.wait_idle();
        show::show(&ui, &page.model());
        advance(Duration::from_secs(1));
        render(&window, size);
        advance(Duration::from_secs(1));
        render(&window, size);
    };
    settle();
    let details = live_bytes();
    page.set_tab(Tab::Releases);
    settle();
    let releases = live_bytes();
    let built =
        i_slint_backend_testing::ElementHandle::find_by_element_type_name(&ui, "ReleaseItem")
            .count();
    // The list is at its top, so the releases built are the first ones;
    // their rows are the ones the list keeps, read again without building.
    let rows = ui.global::<AboutData>().get_releases();
    let words: usize = (0..built)
        .filter_map(|row| rows.row_data(row))
        .flat_map(|release| release.notes.iter().collect::<Vec<_>>())
        .map(|line| line.words.row_count())
        .sum();
    drop(rows);
    page.set_tab(Tab::Details);
    settle();
    let back = live_bytes();
    let over = releases.saturating_sub(details);
    let word_kb = (over as f64 / 1024.0 / words.max(1) as f64 * 100.0).round() / 100.0;
    let allowed = LIST_MB + words as f64 * WORD_KB / 1024.0;
    eprintln!(
        "about_heap: App details {} MB, Release notes {} MB ({built} of {} releases built, {words} words, {word_kb} KB a word), back on App details {} MB",
        mb(details),
        mb(releases),
        page.model().releases.len(),
        mb(back)
    );
    assert!(
        built >= 1 && built < page.model().releases.len().min(10),
        "only the releases in view are built: {built}"
    );
    assert!(words > 0, "the releases built have words");
    assert!(
        mb(over) <= allowed,
        "Release notes hold {} MB over App details for {words} words, {word_kb} KB a word (at most {LIST_MB} MB and {WORD_KB} KB a word: {allowed:.2} MB)",
        mb(over)
    );
    assert!(
        mb(back.saturating_sub(details)) <= 0.5,
        "leaving Release notes gives their rows back: {} MB kept",
        mb(back.saturating_sub(details))
    );
    main.close();
    advance(Duration::from_millis(50));
}
