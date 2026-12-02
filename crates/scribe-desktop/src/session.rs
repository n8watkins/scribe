//! The end of the user's session (sign-out, restart, shut down) or a close
//! the Restart Manager asks for (an installer that must replace files), so a
//! start that Windows ends on purpose is not counted as a failed one by the
//! start guard (`crate::start`), and a close actually closes.
//!
//! On Windows a hidden top-level window on a thread of its own hears
//! `WM_ENDSESSION` (message-only windows are not sent it) and calls back
//! before Windows ends the process. It never delays the session's end: it
//! answers `WM_QUERYENDSESSION` with yes at once, and the callback must be
//! quick. Elsewhere there is nothing to watch (safe mode is Windows only).

use std::sync::OnceLock;

/// Why Windows is ending this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionEnd {
    /// The user signs out, or Windows restarts or shuts down: Windows ends
    /// the process itself once the callbacks return.
    Session,
    /// The Restart Manager asks this app to close (`ENDSESSION_CLOSEAPP`),
    /// and the session goes on: the app must exit by itself, promptly.
    CloseApp,
}

type Callback = Box<dyn Fn(SessionEnd) + Send + Sync>;

/// The callback; one watch per process.
static ON_END: OnceLock<Callback> = OnceLock::new();

/// `ENDSESSION_CLOSEAPP`, the Restart Manager's close, in `WM_ENDSESSION`'s
/// `lParam`.
const ENDSESSION_CLOSEAPP: isize = 0x0000_0001;

/// What a `WM_ENDSESSION` with this `lParam` means.
pub fn session_end_from(lparam: isize) -> SessionEnd {
    if lparam & ENDSESSION_CLOSEAPP != 0 {
        SessionEnd::CloseApp
    } else {
        SessionEnd::Session
    }
}

/// Calls `on_end` when Windows ends the session (just before it ends this
/// process) or the Restart Manager asks the app to close. Returns whether
/// the watch runs (one per process; `false` elsewhere and on a second
/// call). `on_end` runs on the watch's thread.
pub fn watch_end(on_end: impl Fn(SessionEnd) + Send + Sync + 'static) -> bool {
    if ON_END.set(Box::new(on_end)).is_err() {
        return false;
    }
    #[cfg(windows)]
    {
        windows::watch()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW,
        TranslateMessage, MSG, WM_ENDSESSION, WM_QUERYENDSESSION, WNDCLASSW, WS_EX_TOOLWINDOW,
        WS_POPUP,
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    unsafe extern "system" fn session_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            // Never stand in the way of a sign-out.
            WM_QUERYENDSESSION => 1,
            WM_ENDSESSION => {
                if wparam != 0 {
                    if let Some(on_end) = super::ON_END.get() {
                        on_end(super::session_end_from(lparam));
                    }
                }
                0
            }
            // SAFETY: the arguments are the ones Windows passed in.
            _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        }
    }

    pub fn watch() -> bool {
        let (created, answer) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("session-end".into())
            .spawn(move || {
                let class = wide("ScribeSessionEndWatch");
                let title = wide("");
                // SAFETY: the class and title buffers outlive the calls; the
                // window procedure is a plain function; null parent, menu and
                // creation data are allowed.
                let hwnd = unsafe {
                    let instance = GetModuleHandleW(std::ptr::null());
                    let class_info = WNDCLASSW {
                        lpfnWndProc: Some(session_proc),
                        hInstance: instance,
                        lpszClassName: class.as_ptr(),
                        ..std::mem::zeroed()
                    };
                    RegisterClassW(&class_info);
                    CreateWindowExW(
                        WS_EX_TOOLWINDOW,
                        class.as_ptr(),
                        title.as_ptr(),
                        WS_POPUP,
                        0,
                        0,
                        0,
                        0,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        instance,
                        std::ptr::null(),
                    )
                };
                let _ = created.send(!hwnd.is_null());
                if hwnd.is_null() {
                    return;
                }
                // SAFETY: a zeroed MSG is valid; the loop pumps this
                // thread's own window until the process ends.
                let mut msg: MSG = unsafe { std::mem::zeroed() };
                while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
                    unsafe {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            });
        spawned.is_ok() && answer.recv().unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restart_manager_close_is_told_from_a_session_end() {
        assert_eq!(session_end_from(0), SessionEnd::Session);
        // ENDSESSION_LOGOFF (0x80000000) alone is a sign-out.
        assert_eq!(session_end_from(0x8000_0000), SessionEnd::Session);
        assert_eq!(session_end_from(1), SessionEnd::CloseApp);
        assert_eq!(session_end_from(0x8000_0001), SessionEnd::CloseApp);
    }
}
