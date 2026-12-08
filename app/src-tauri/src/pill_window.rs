//! The floating pill must never take the foreground.
//!
//! The pill appears while the user is dictating into another app. On Windows
//! a window that is shown the usual way (`ShowWindow(SW_SHOW)`, which is what
//! Tauri's `show()` does once a window exists) or clicked is activated: the
//! app in front loses activation, and a game in exclusive full screen
//! minimizes when that happens. The config's `"focus": false` only covers
//! the window's first show, and Scribe creates the pill hidden.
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
//! - `WS_EX_NOACTIVATE` alone does not stop a click: the click lands in the
//!   web view, which moves the keyboard focus to its own window inside the
//!   pill, and `SetFocus` on a window whose top-level window is not active
//!   activates that top-level window (the Windows end-to-end run showed the
//!   pill taking the foreground at the click). wry does the same at the start
//!   of a drag (`WM_ENTERSIZEMOVE`: `MoveFocus` into the web view). So a
//!   computer-based-training hook (`WH_CBT`) on the thread that owns the
//!   pill refuses every activation of the pill, whatever asks for it, and
//!   logs each refusal.
//!
//! The Windows end-to-end test (app/e2e/windows/run.py, "Over a full-screen
//! game") checks the styles and that the foreground never moves, for a show,
//! a click and a drag.
//!
//! macOS and Linux keep Tauri's `show()` and `hide()` (docs/PARITY.md).

/// Applied to the pill's window builder before it is built.
pub fn configure<'a, R: tauri::Runtime, M: tauri::Manager<R>>(
    builder: tauri::WebviewWindowBuilder<'a, R, M>,
) -> tauri::WebviewWindowBuilder<'a, R, M> {
    // WS_EX_NOACTIVATE: a click on the pill itself never activates it.
    #[cfg(windows)]
    let builder = builder.focusable(false);
    builder
}

/// Shows or hides the pill without ever activating it. Called on the thread
/// that owns the pill (Tauri runs synchronous commands on the main thread).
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
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetWindowLongPtrW, GetWindowThreadProcessId, SetWindowLongPtrW,
        SetWindowPos, SetWindowsHookExW, CBTACTIVATESTRUCT, GWL_EXSTYLE, HCBT_ACTIVATE, HHOOK,
        HWND_TOPMOST, SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, WH_CBT, WS_EX_APPWINDOW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };

    /// The pill's window, for the activation guard.
    static PILL: AtomicIsize = AtomicIsize::new(0);
    /// Whether the activation guard is installed (once, for the process).
    static GUARDED: AtomicBool = AtomicBool::new(false);

    /// The extended styles the pill must have when shown, from its current ones.
    pub(super) fn pill_ex_style(current: u32) -> u32 {
        (current | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0) & !WS_EX_APPWINDOW.0
    }

    /// Refuses the activation of the pill (a nonzero answer to
    /// `HCBT_ACTIVATE`); everything else goes on as usual.
    unsafe extern "system" fn refuse_pill_activation(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let pill = PILL.load(Ordering::Relaxed);
        if code == HCBT_ACTIVATE as i32 && pill != 0 && wparam.0 as isize == pill {
            let by_mouse = lparam.0 != 0
                && unsafe { &*(lparam.0 as *const CBTACTIVATESTRUCT) }
                    .fMouse
                    .as_bool();
            log::info!("Kept the pill from being activated (by the mouse: {by_mouse})");
            return LRESULT(1);
        }
        unsafe { CallNextHookEx(HHOOK::default(), code, wparam, lparam) }
    }

    /// Installs the activation guard on this thread, which must own the pill.
    fn guard_activation(hwnd: HWND) {
        PILL.store(hwnd.0 as isize, Ordering::Relaxed);
        if GUARDED.load(Ordering::Relaxed) {
            return;
        }
        let owner = unsafe { GetWindowThreadProcessId(hwnd, None) };
        let this_thread = unsafe { GetCurrentThreadId() };
        if owner != this_thread {
            log::warn!("The pill's activation guard must be set from the pill's own thread");
            return;
        }
        match unsafe {
            SetWindowsHookExW(
                WH_CBT,
                Some(refuse_pill_activation),
                HINSTANCE::default(),
                this_thread,
            )
        } {
            Ok(_) => GUARDED.store(true, Ordering::Relaxed),
            Err(error) => log::warn!("Could not guard the pill against activation: {error}"),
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

        guard_activation(hwnd);
        // Set again before every show: Tauri rewrites the extended styles
        // from its own flags whenever one of them changes, and it knows
        // nothing of WS_EX_TOOLWINDOW. Changed while hidden, so the taskbar
        // never lists the pill.
        let current = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        let wanted = pill_ex_style(current);
        let mut flags = SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
        if wanted != current {
            unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, wanted as isize) };
            flags |= SWP_FRAMECHANGED;
        }
        // Topmost, and shown where it is, without activation.
        unsafe { SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags) }
            .map_err(|error| format!("could not show the pill: {error}"))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_pill_is_a_no_activate_topmost_tool_window_off_the_taskbar() {
            let style = pill_ex_style(WS_EX_APPWINDOW.0 | WS_EX_TOPMOST.0);
            assert_ne!(style & WS_EX_NOACTIVATE.0, 0);
            assert_ne!(style & WS_EX_TOOLWINDOW.0, 0);
            assert_ne!(style & WS_EX_TOPMOST.0, 0);
            assert_eq!(style & WS_EX_APPWINDOW.0, 0);
        }
    }
}
