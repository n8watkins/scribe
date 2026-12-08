//! The floating pill must never take the foreground.
//!
//! The pill appears while the user is dictating into another app. On Windows
//! a window that is shown the usual way (`ShowWindow(SW_SHOW)`, which is what
//! Tauri's `show()` does once a window exists) is activated: the app in front
//! loses activation, and a game in full screen minimizes when that happens.
//! The config's `"focus": false` only covers the window's first show, and
//! Scribe creates the pill hidden.
//!
//! So on Windows:
//!
//! - The pill is a no-activate tool window (`WS_EX_NOACTIVATE`;
//!   `WS_EX_TOOLWINDOW` and no `WS_EX_APPWINDOW`: not in the taskbar or
//!   Alt+Tab), shown and hidden here with `SetWindowPos(SWP_SHOWWINDOW |
//!   SWP_NOACTIVATE)` and `SWP_HIDEWINDOW`, never through Tauri's `show()`
//!   and `hide()`. Tauri keeps its own visible flag for the window, which then
//!   stays "hidden"; Tauri only acts on that flag when it changes, and nothing
//!   else changes it for the pill, so the two never fight.
//! - A mouse-down in the pill's web view still activates the pill (the web
//!   view takes the keyboard focus, and that activates the window it is in;
//!   no window style stops it). So while a full-screen app is in front, the
//!   pill takes no mouse input at all: it is click-through
//!   (`WS_EX_TRANSPARENT | WS_EX_LAYERED`, what tao's
//!   `set_ignore_cursor_events` sets, applied here because tao would hide the
//!   pill on any flag change, see above), and a click lands in the app below.
//!   The hotkey stops the dictation there. In front of any other window the
//!   pill keeps its click to stop, drag and Copy.
//!
//! "Full screen" is either Windows' own answer that a Direct3D app runs in
//! exclusive full screen (`SHQueryUserNotificationState`), or a foreground
//! window with no title bar covering its whole monitor, which is what a
//! borderless full-screen game or a full-screen video is. A maximized window
//! keeps its title bar and does not count; the desktop and the taskbar never
//! do. It is decided when the pill is shown and again on every foreground
//! change while it is visible.
//!
//! The Windows end-to-end test (app/e2e/windows/run.py, "Over a full-screen
//! game" and "Over a normal window") checks all of it.
//!
//! macOS and Linux keep Tauri's `show()` and `hide()` (docs/PARITY.md).

/// Applied to the pill's window builder before it is built.
pub fn configure<'a, R: tauri::Runtime, M: tauri::Manager<R>>(
    builder: tauri::WebviewWindowBuilder<'a, R, M>,
) -> tauri::WebviewWindowBuilder<'a, R, M> {
    // WS_EX_NOACTIVATE from the start.
    #[cfg(windows)]
    let builder = builder.focusable(false);
    builder
}

/// Shows or hides the pill without ever activating it. Called on the main
/// thread, which owns the pill (Tauri runs synchronous commands there).
pub fn set_visible<R: tauri::Runtime>(
    window: &tauri::WebviewWindow<R>,
    visible: bool,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        let handle = window.hwnd().map_err(|error| error.to_string())?;
        windows_impl::set_visible(handle.0 as isize, visible)
    }
    #[cfg(not(windows))]
    {
        let shown = if visible {
            window.show()
        } else {
            window.hide()
        };
        shown.map_err(|error| error.to_string())
    }
}

#[cfg(windows)]
mod windows_impl {
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use windows::Win32::Foundation::{HMODULE, HWND, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
    use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
        GetWindowThreadProcessId, IsWindowVisible, SetWindowLongPtrW, SetWindowPos,
        EVENT_SYSTEM_FOREGROUND, GWL_EXSTYLE, GWL_STYLE, HWND_TOPMOST, SET_WINDOW_POS_FLAGS,
        SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER,
        SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, WINEVENT_OUTOFCONTEXT, WS_CAPTION,
        WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT,
    };

    /// The pill's window, for the foreground watch.
    static PILL: AtomicIsize = AtomicIsize::new(0);
    /// Whether the foreground watch is installed (once, for the process).
    static WATCHING: AtomicBool = AtomicBool::new(false);
    /// Whether the pill is click-through now, to log each change once.
    static CLICK_THROUGH: AtomicBool = AtomicBool::new(false);

    /// Windows of the desktop and the taskbar, which cover a monitor without
    /// being a full-screen app.
    const SHELL_CLASSES: [&str; 4] = [
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
    ];

    /// The extended styles the pill must have when shown, from its current
    /// ones: a no-activate topmost tool window, click-through or not.
    pub(super) fn pill_ex_style(current: u32, click_through: bool) -> u32 {
        let style = (current | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0)
            & !WS_EX_APPWINDOW.0;
        let pass_through = WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0;
        if click_through {
            style | pass_through
        } else {
            style & !pass_through
        }
    }

    /// Whether `window` covers all of `monitor`.
    pub(super) fn covers(window: &RECT, monitor: &RECT) -> bool {
        window.left <= monitor.left
            && window.top <= monitor.top
            && window.right >= monitor.right
            && window.bottom >= monitor.bottom
    }

    /// Whether the app in front runs in full screen (see the module docs).
    fn full_screen_in_front() -> bool {
        if unsafe { SHQueryUserNotificationState() }
            .is_ok_and(|state| state == QUNS_RUNNING_D3D_FULL_SCREEN)
        {
            return true;
        }
        let front = unsafe { GetForegroundWindow() };
        if front.is_invalid() {
            return false;
        }
        let mut process = 0u32;
        unsafe { GetWindowThreadProcessId(front, Some(&mut process)) };
        if process == unsafe { GetCurrentProcessId() } {
            return false;
        }
        let mut class = [0u16; 64];
        let length = unsafe { GetClassNameW(front, &mut class) }.max(0) as usize;
        if SHELL_CLASSES.contains(&String::from_utf16_lossy(&class[..length]).as_str()) {
            return false;
        }
        let style = unsafe { GetWindowLongPtrW(front, GWL_STYLE) } as u32;
        if style & WS_CAPTION.0 == WS_CAPTION.0 {
            return false;
        }
        let mut window = RECT::default();
        if unsafe { GetWindowRect(front, &mut window) }.is_err() {
            return false;
        }
        let mut monitor = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let found = unsafe {
            GetMonitorInfoW(
                MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            )
        };
        found.as_bool() && covers(&window, &monitor.rcMonitor)
    }

    /// Sets the pill's extended styles for the app in front; `extra` are the
    /// `SetWindowPos` flags of a show.
    fn apply_styles(hwnd: HWND, extra: SET_WINDOW_POS_FLAGS) -> windows::core::Result<()> {
        let click_through = full_screen_in_front();
        if CLICK_THROUGH.swap(click_through, Ordering::Relaxed) != click_through {
            if click_through {
                log::info!("The pill lets clicks through: a full-screen app is in front");
            } else {
                log::info!("The pill takes clicks again: no full-screen app is in front");
            }
        }
        // Set before every show and on every foreground change: Tauri
        // rewrites the extended styles from its own flags whenever one of
        // them changes, and it knows nothing of WS_EX_TOOLWINDOW.
        let current = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        let wanted = pill_ex_style(current, click_through);
        let mut flags = extra | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
        if wanted != current {
            unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, wanted as isize) };
            flags |= SWP_FRAMECHANGED;
        } else if extra.0 == 0 {
            return Ok(());
        }
        // Topmost, where it is, without activation.
        unsafe { SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags) }
    }

    unsafe extern "system" fn on_foreground_change(
        _hook: HWINEVENTHOOK,
        _event: u32,
        _window: HWND,
        _object: i32,
        _child: i32,
        _thread: u32,
        _time: u32,
    ) {
        let hwnd = HWND(PILL.load(Ordering::Relaxed) as *mut _);
        if !hwnd.is_invalid() && unsafe { IsWindowVisible(hwnd) }.as_bool() {
            if let Err(error) = apply_styles(hwnd, SET_WINDOW_POS_FLAGS(0)) {
                log::warn!("Could not update the pill for the app in front: {error}");
            }
        }
    }

    /// Follows foreground changes, on this (the main) thread's message loop.
    fn watch_foreground(hwnd: HWND) {
        PILL.store(hwnd.0 as isize, Ordering::Relaxed);
        if WATCHING.swap(true, Ordering::Relaxed) {
            return;
        }
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                HMODULE::default(),
                Some(on_foreground_change),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if hook.is_invalid() {
            log::warn!("Could not follow the app in front for the pill");
        }
    }

    pub(super) fn set_visible(window: isize, visible: bool) -> Result<(), String> {
        let hwnd = HWND(window as *mut _);
        if !visible {
            return unsafe {
                SetWindowPos(
                    hwnd,
                    HWND::default(),
                    0,
                    0,
                    0,
                    0,
                    SWP_HIDEWINDOW
                        | SWP_NOACTIVATE
                        | SWP_NOMOVE
                        | SWP_NOSIZE
                        | SWP_NOZORDER
                        | SWP_NOOWNERZORDER,
                )
            }
            .map_err(|error| format!("could not hide the pill: {error}"));
        }
        watch_foreground(hwnd);
        apply_styles(hwnd, SWP_SHOWWINDOW)
            .map_err(|error| format!("could not show the pill: {error}"))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_pill_is_a_no_activate_topmost_tool_window_off_the_taskbar() {
            for click_through in [false, true] {
                let style = pill_ex_style(WS_EX_APPWINDOW.0 | WS_EX_TOPMOST.0, click_through);
                assert_ne!(style & WS_EX_NOACTIVATE.0, 0);
                assert_ne!(style & WS_EX_TOOLWINDOW.0, 0);
                assert_ne!(style & WS_EX_TOPMOST.0, 0);
                assert_eq!(style & WS_EX_APPWINDOW.0, 0);
            }
        }

        #[test]
        fn over_a_full_screen_app_the_pill_lets_clicks_through_and_takes_them_again_after() {
            let through = pill_ex_style(0, true);
            assert_ne!(through & WS_EX_TRANSPARENT.0, 0);
            assert_ne!(through & WS_EX_LAYERED.0, 0);
            let back = pill_ex_style(through, false);
            assert_eq!(back & (WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0), 0);
        }

        #[test]
        fn a_window_covers_its_monitor_only_when_it_spans_all_of_it() {
            let monitor = RECT {
                left: 0,
                top: 0,
                right: 2560,
                bottom: 1440,
            };
            assert!(covers(&monitor, &monitor));
            // A maximized window's frame hangs over the edges; still covers.
            let over = RECT {
                left: -8,
                top: -8,
                right: 2568,
                bottom: 1448,
            };
            assert!(covers(&over, &monitor));
            // Above the taskbar only.
            let work_area = RECT {
                left: 0,
                top: 0,
                right: 2560,
                bottom: 1392,
            };
            assert!(!covers(&work_area, &monitor));
        }
    }
}
