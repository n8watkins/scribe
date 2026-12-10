//! The Models and language page keeps nothing once it closes: opening it
//! (with its catalog) and leaving it again and again leaves no controller,
//! no job thread and none of what it showed behind. The Windows proof's
//! memory check (`native/scripts/models.ps1`, M) measures the same.
//!
//! Unsafe code here is only the counting allocator: `GlobalAlloc` is an
//! unsafe trait, and each call goes straight to the system allocator.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

/// Counts the bytes this test binary holds, so the test sees whether an
/// opening leaves anything behind.
struct Counting;

static LIVE: AtomicIsize = AtomicIsize::new(0);

// SAFETY: every call goes straight to the system allocator; the counter
// only adds and takes the sizes it was asked for.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout, unchanged.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: a pointer this allocator gave out, with its layout.
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: as the caller asked, with the same pointer and layout.
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            LIVE.fetch_add(
                new_size as isize - layout.size() as isize,
                Ordering::Relaxed,
            );
        }
        p
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

use scribe_native::{
    nav::Page, pages::models::fixtures::FixtureModels, state::ShellState, window::MainWindow,
};
use slint::{ComponentHandle, Model};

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

#[test]
fn reopening_the_page_keeps_nothing_of_the_last_one() {
    i_slint_backend_testing::init_integration_test_with_mock_time();

    let state = Arc::new(ShellState::new());
    let main = MainWindow::new(true, state.clone(), None);
    let announce = state.clone();
    let engine = Arc::new(FixtureModels::new(None).with_emit(move |e| announce.apply(e)));
    main.use_models(engine.clone());
    main.open_without_focus().unwrap();
    let ui = main.window().unwrap();

    let mut gone = Vec::new();
    let mut held = Vec::new();
    for _ in 0..6 {
        main.navigate(Page::ModelsLanguage);
        pump(&main);
        let page = main.models().expect("the page opened");
        page.toggle_catalog();
        pump(&main);
        assert!(page.model().view().catalog_open, "the catalog opened");
        gone.push(page.downgrade());
        drop(page);
        main.navigate(Page::Home);
        pump(&main);
        assert!(main.models().is_none());
        // The probe's thread may still be ending; let it.
        let deadline = Instant::now() + Duration::from_secs(10);
        while gone.iter().any(|w| w.upgrade().is_some()) && Instant::now() < deadline {
            pump(&main);
            std::thread::yield_now();
        }
        held.push(LIVE.load(Ordering::Relaxed));
    }
    eprintln!("bytes held after each closing: {held:?}");
    // The first closing is the base (what a first opening sets up for good,
    // as the fixture's own state). Five reopenings may add only the
    // fixture's call log, a few hundred bytes each: never a page's worth.
    let added = held[5] - held[0];
    assert!(
        added < 32 * 1024,
        "five reopenings kept {added} bytes: {held:?}"
    );
    // The probe runs on a thread of its own and holds the page only weakly;
    // give each its moment to end.
    let deadline = Instant::now() + Duration::from_secs(10);
    while gone.iter().any(|w| w.upgrade().is_some()) && Instant::now() < deadline {
        pump(&main);
        std::thread::yield_now();
    }
    let alive = gone.iter().filter(|w| w.upgrade().is_some()).count();
    assert_eq!(alive, 0, "{alive} of 6 closed pages are still alive");

    let data = ui.global::<scribe_native::ui::ModelsData>();
    assert_eq!(data.get_rows().row_count(), 0, "the rows are let go");
    assert!(!data.get_catalog_open());
}
