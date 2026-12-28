//! The real pill window on a real monitor whose resolution changes under it,
//! while it is shown and while it is hidden: it comes back where it can be
//! seen, and returns to the user's own place with the old resolution. It
//! changes the display and opens a window, so it runs on a GitHub-hosted
//! Windows machine only and does nothing anywhere else.
#![allow(unsafe_code)]

#[cfg(not(windows))]
fn main() {
    println!("skipped: Windows only");
}

#[cfg(windows)]
fn main() {
    if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true") {
        println!("skipped: it changes the display, so it runs on a GitHub-hosted runner only");
        return;
    }
    windows::run();
}

#[cfg(windows)]
mod windows {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use scribe_core::{
        app_state::{AppStateSnapshot, AppStatus},
        core::CoreCell,
        events::CoreEvent,
        settings::{AppSettings, PillDisplayMode},
    };
    use scribe_native::{pill::PillSettings, pill_window, place::Rect, win, window};
    use slint::ComponentHandle;
    use windows_sys::Win32::Graphics::Gdi::{
        CDS_FULLSCREEN, ChangeDisplaySettingsW, DEVMODEW, DISP_CHANGE_SUCCESSFUL, DM_PELSHEIGHT,
        DM_PELSWIDTH, EnumDisplaySettingsW,
    };

    /// Every resolution the display offers.
    fn resolutions() -> Vec<(u32, u32)> {
        let mut found = Vec::new();
        for index in 0.. {
            // SAFETY: DEVMODEW is plain data, valid when zeroed; its size is
            // set, and it outlives the call that fills it.
            let mode = unsafe {
                let mut mode: DEVMODEW = std::mem::zeroed();
                mode.dmSize = size_of::<DEVMODEW>() as u16;
                if EnumDisplaySettingsW(std::ptr::null(), index, &raw mut mode) == 0 {
                    break;
                }
                mode
            };
            found.push((mode.dmPelsWidth, mode.dmPelsHeight));
        }
        found
    }

    /// Changes the resolution for now, as a game in full screen does.
    fn change_to((width, height): (u32, u32)) {
        // SAFETY: as `resolutions`.
        let changed = unsafe {
            let mut mode: DEVMODEW = std::mem::zeroed();
            mode.dmSize = size_of::<DEVMODEW>() as u16;
            mode.dmPelsWidth = width;
            mode.dmPelsHeight = height;
            mode.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT;
            ChangeDisplaySettingsW(&raw const mode, CDS_FULLSCREEN)
        };
        assert_eq!(changed, DISP_CHANGE_SUCCESSFUL, "to {width}x{height}");
        println!("the display is {width}x{height}: {:?}", win::monitors());
    }

    /// Runs `f` on the UI thread and hands back what it says.
    fn on_ui<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
        let (sender, answer) = mpsc::channel();
        slint::invoke_from_event_loop(move || {
            let _ = sender.send(f());
        })
        .expect("the event loop runs");
        answer
            .recv_timeout(Duration::from_secs(20))
            .expect("the UI thread answers")
    }

    fn status(status: AppStatus) {
        on_ui(move || {
            pill_window::with(|pill| {
                pill.on_event(&CoreEvent::AppState(AppStateSnapshot {
                    status,
                    error: None,
                    updated_at: Default::default(),
                }))
            })
        });
    }

    /// Where the pill is while it is on screen.
    fn seen() -> Option<Rect> {
        on_ui(|| {
            pill_window::with(|pill| {
                let (x, y) = pill.position();
                let size = pill.window()?.window().size();
                pill.shown().then_some(Rect {
                    x,
                    y,
                    w: size.width as i32,
                    h: size.height as i32,
                })
            })
            .flatten()
        })
    }

    fn wait_for(what: &str, right: impl Fn(Option<Rect>) -> bool) {
        let start = Instant::now();
        loop {
            let now = seen();
            if right(now) {
                println!("{what}: {now:?} after {:?}", start.elapsed());
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "{what}: the pill is at {now:?}, the monitors are {:?}",
                win::monitors()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn script(large: (u32, u32), small: (u32, u32), own: (i32, i32)) {
        let at_home = move |pill: Option<Rect>| pill.is_some_and(|p| (p.x, p.y) == own);
        let inside_small = move |pill: Option<Rect>| {
            pill.is_some_and(|p| {
                p.x >= 0 && p.y >= 0 && p.x + p.w <= small.0 as i32 && p.y + p.h <= small.1 as i32
            })
        };
        status(AppStatus::Recording);
        wait_for("shown in its own place", at_home);
        change_to(small);
        wait_for("the resolution dropped under it", inside_small);
        change_to(large);
        wait_for("the resolution is back", at_home);

        status(AppStatus::Idle);
        wait_for("hidden", |pill| pill.is_none());
        change_to(small);
        status(AppStatus::Recording);
        wait_for("it dropped while the pill was hidden", inside_small);
        status(AppStatus::Idle);
        change_to(large);
        status(AppStatus::Recording);
        wait_for("it came back while the pill was hidden", at_home);
    }

    pub fn run() {
        let mut offered = resolutions();
        offered.retain(|(w, h)| *w >= 800 && *h >= 600);
        let large = *offered.iter().max_by_key(|(w, h)| w * h).expect("a mode");
        let small = *offered
            .iter()
            .filter(|(w, h)| w + 200 <= large.0 && h + 200 <= large.1)
            .max_by_key(|(w, h)| w * h)
            .unwrap_or_else(|| panic!("one resolution only: {offered:?}"));
        change_to(large);
        // The bottom right corner, which the small resolution does not have.
        let own = (large.0 as i32 - 180, large.1 as i32 - 80);

        window::select_backend().expect("the winit backend");
        let settings = AppSettings {
            show_floating_pill: true,
            pill_display_mode: PillDisplayMode::Visualizer,
            pill_x: Some(own.0),
            pill_y: Some(own.1),
            ..AppSettings::default()
        };
        pill_window::start(CoreCell::new(), Some(PillSettings::from(&settings)), None);

        let script = std::thread::spawn(move || {
            let ran = std::panic::catch_unwind(|| script(large, small, own));
            // SAFETY: no mode: the one in the registry comes back.
            unsafe { ChangeDisplaySettingsW(std::ptr::null(), 0) };
            let _ = slint::invoke_from_event_loop(|| {
                pill_window::stop();
                let _ = slint::quit_event_loop();
            });
            ran.is_ok()
        });
        slint::run_event_loop_until_quit().expect("the event loop runs");
        assert!(script.join().unwrap(), "see the panic above");
    }
}
