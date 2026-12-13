//! What About's Release notes hold while they are shown, headless: the
//! Rust heap (the shell's own count, `heap::Counting`, which the binary
//! installs too) with the window on App details and then on Release notes,
//! drawn by Slint's software renderer in the bundled Inter at 1120 x 760, on
//! the bundled changelog. The list builds only the releases in view; what
//! they hold is the notes' elements, one per word (`ui/update/flow.slint`),
//! nearly all of it Slint's bindings and their dependencies. Before the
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
use scribe_native::ui::Theme;
use scribe_native::update_fonts::UpdateFonts;
use scribe_native::window::MainWindow;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// At most this much more Rust heap with Release notes shown than on App
/// details (measured 3.61 MB after the change, 5.95 MB before it).
const RELEASE_NOTES_MB: f64 = 4.5;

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
    page.set_tab(Tab::Details);
    settle();
    let back = live_bytes();
    let over = mb(releases.saturating_sub(details));
    eprintln!(
        "about_heap: App details {} MB, Release notes {} MB ({built} of {} releases built), back on App details {} MB",
        mb(details),
        mb(releases),
        page.model().releases.len(),
        mb(back)
    );
    assert!(
        built >= 1 && built < page.model().releases.len().min(10),
        "only the releases in view are built: {built}"
    );
    assert!(
        over <= RELEASE_NOTES_MB,
        "Release notes hold {over} MB over App details (at most {RELEASE_NOTES_MB})"
    );
    assert!(
        mb(back.saturating_sub(details)) <= 0.5,
        "leaving Release notes gives their rows back: {} MB kept",
        mb(back.saturating_sub(details))
    );
    main.close();
    advance(Duration::from_millis(50));
}
