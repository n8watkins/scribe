//! The floating pill must never take the foreground.
//!
//! The pill appears while the user is dictating into another app. On Windows
//! a window that is shown the usual way (`ShowWindow(SW_SHOW)`, which is what
//! Tauri's `show()` does once a window exists) or clicked is activated: the
//! app in front loses activation, and a game in exclusive full screen
//! minimizes when that happens. The config's `"focus": false` only covers
//! the window's first show, and Scribe creates the pill hidden.
//!
//! So on Windows the pill is a no-activate tool window (`WS_EX_NOACTIVATE`:
//! never activated by a click either; `WS_EX_TOOLWINDOW` and no
//! `WS_EX_APPWINDOW`: not in the taskbar or Alt+Tab), and it is shown and
//! hidden here with `SetWindowPos(SWP_SHOWWINDOW | SWP_NOACTIVATE)` and
//! `SWP_HIDEWINDOW`, never through Tauri's `show()` and `hide()`. Tauri keeps
//! its own visible flag for the window, which then stays "hidden"; Tauri only
//! acts on that flag when it changes, and nothing else changes it for the
//! pill, so the two never fight.
//!
//! A click lands on the web view's own windows inside the pill, not on the
//! pill itself, and the web view (Chromium) answers `WM_MOUSEACTIVATE` with
//! "activate" unless the window it sits in is `WS_EX_NOACTIVATE`. So every
//! window inside the pill gets that style too, on each show (the web view
//! makes its windows when it likes). The pill's own window procedure is
//! subclassed to answer `WM_MOUSEACTIVATE` with "don't activate", and to keep
//! the start of a drag (`WM_ENTERSIZEMOVE`) from wry, which would otherwise
//! move the keyboard focus into the web view, activating the pill.
//!
//! The Windows end-to-end test
//! (app/e2e/windows/run.py, "Over a full-screen game") checks the styles
//! and that the foreground never moves.
//!
//! macOS and Linux keep Tauri's `show()` and `hide()`, which do not take the
//! focus from the app in front there (docs/PARITY.md).

/// Applied to the pill's window builder before it is built.
pub fn configure<'a, R: tauri::Runtime, M: tauri::Manager<R>>(
    builder: tauri::WebviewWindowBuilder<'a, R, M>,
) -> tauri::WebviewWindowBuilder<'a, R, M> {
    // WS_EX_NOACTIVATE: a click on the pill (stop, drag) never activates it.
    #[cfg(windows)]
    let builder = builder.focusable(false);
    builder
}

/// Shows or hides the pill without ever activating it.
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
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE,
        HWND_TOPMOST, SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, WM_ENTERSIZEMOVE,
        WM_MOUSEACTIVATE, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };

    /// `WM_MOUSEACTIVATE`'s "don't activate, and pass the click on".
    const MA_NOACTIVATE: isize = 3;
    /// This module's subclass of the pill's window procedure.
    const SUBCLASS_ID: usize = 0x5C21_B111;

    unsafe extern "system" fn pill_subclass(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        match message {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE),
            // wry answers this with MoveFocus into the web view, which
            // activates the pill as the user drags it. tao only marks
            // "in a move" with it, which the pill never needs.
            WM_ENTERSIZEMOVE => LRESULT(0),
            _ => unsafe { DefSubclassProc(hwnd, message, wparam, lparam) },
        }
    }

    unsafe extern "system" fn no_activate_child(child: HWND, _: LPARAM) -> BOOL {
        let current = unsafe { GetWindowLongPtrW(child, GWL_EXSTYLE) } as u32;
        if current & WS_EX_NOACTIVATE.0 == 0 {
            unsafe {
                SetWindowLongPtrW(child, GWL_EXSTYLE, (current | WS_EX_NOACTIVATE.0) as isize)
            };
        }
        BOOL(1)
    }

    /// Every window inside the pill, including the web view's windows in its
    /// own processes, becomes `WS_EX_NOACTIVATE`, and the pill's window
    /// procedure is subclassed (again: a repeat call only replaces it, and the
    /// first one comes after wry's own subclass, so this one runs first).
    fn never_activate_on_click(hwnd: HWND) {
        unsafe {
            let _ = EnumChildWindows(hwnd, Some(no_activate_child), LPARAM(0));
            let _ = SetWindowSubclass(hwnd, Some(pill_subclass), SUBCLASS_ID, 0);
        }
    }

    /// The extended styles the pill must have when shown, from its current ones.
    pub(super) fn pill_ex_style(current: u32) -> u32 {
        (current | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0) & !WS_EX_APPWINDOW.0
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

        // Set again before every show: Tauri rewrites the extended styles
        // from its own flags whenever one of them changes, and it knows
        // nothing of WS_EX_TOOLWINDOW. Changed while hidden, so the taskbar
        // never lists the pill.
        never_activate_on_click(hwnd);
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
