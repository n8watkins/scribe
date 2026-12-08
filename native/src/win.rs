//! The Windows calls the shell shows and hides its window with. Slint
//! activates a window every time it shows it again (`spikes/slint-trial`,
//! RESULTS.md, surprise 1), so after the first show the window is shown and
//! hidden here, and it takes the focus only when the user asked for it.
//!
//! The only module of the crate that may use unsafe code.
#![allow(unsafe_code)]

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowRect, IsIconic, IsWindowVisible, MB_ICONWARNING, MB_OK,
    MB_SETFOREGROUND, MessageBoxW, SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE, SendMessageW,
    SetForegroundWindow, ShowWindow, WM_DPICHANGED,
};

/// Says `text` in a message box and waits for the user to close it. A
/// release build has no console, so this is the only way a refusal to start
/// reaches the person who started the exe. It writes nothing to disk. Never
/// call it when nobody is at the keyboard (`Args::may_show_dialog`).
pub fn warn_box(title: &str, text: &str) {
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let (title, text) = (wide(title), wide(text));
    // SAFETY: both strings are NUL-terminated UTF-16 that outlive the call,
    // and a null owner window is allowed.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
        );
    }
}

/// A top-level window of this process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hwnd(pub isize);

impl Hwnd {
    fn raw(self) -> HWND {
        self.0 as HWND
    }
}

/// The native window behind a Slint window, once it exists.
pub fn hwnd_of(window: &slint::Window) -> Option<Hwnd> {
    use slint::winit_030::WinitWindowAccessor;
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    window
        .with_winit_window(|window| match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(Hwnd(handle.hwnd.get())),
            _ => None,
        })
        .flatten()
}

/// Shows the window where it is without giving it the focus.
pub fn show_inactive(window: Hwnd) {
    // SAFETY: the handle is a live window of this process's UI thread, and
    // these calls take no pointers.
    unsafe {
        ShowWindow(window.raw(), SW_SHOWNOACTIVATE);
    }
}

/// Shows the window and brings it to the front: only when the user asked
/// for the window (a second launch, the dashboard hotkey).
pub fn show_active(window: Hwnd) {
    // SAFETY: as `show_inactive`.
    unsafe {
        let show = if IsIconic(window.raw()) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        ShowWindow(window.raw(), show);
        SetForegroundWindow(window.raw());
    }
}

pub fn hide(window: Hwnd) {
    // SAFETY: as `show_inactive`.
    unsafe {
        ShowWindow(window.raw(), SW_HIDE);
    }
}

/// Sends the window the message Windows sends when it lands on a monitor
/// with another scale (`WM_DPICHANGED`, with the window's own rectangle as
/// the suggested one), so a proof run on a one-monitor CI runner exercises
/// the toolkit's handling of a mixed-scale move. Only the proof screen
/// calls it (`proof`). It must be sent from inside the process: the message
/// carries a pointer.
pub fn send_dpi_changed(window: Hwnd, dpi: u32) {
    let mut suggested = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: the handle is a live window of this process's UI thread, which
    // this runs on; `suggested` is a valid RECT that outlives both calls, and
    // the message is handled before `SendMessageW` returns.
    unsafe {
        if GetWindowRect(window.raw(), &mut suggested) == 0 {
            return;
        }
        let both = ((dpi & 0xffff) | ((dpi & 0xffff) << 16)) as usize;
        SendMessageW(
            window.raw(),
            WM_DPICHANGED,
            both,
            std::ptr::from_ref(&suggested) as isize,
        );
    }
}

pub fn is_visible(window: Hwnd) -> bool {
    // SAFETY: as `show_inactive`.
    unsafe { IsWindowVisible(window.raw()) != 0 }
}

/// Whether the window is the one the user is working in.
pub fn is_foreground(window: Hwnd) -> bool {
    // SAFETY: takes no arguments.
    unsafe { GetForegroundWindow() == window.raw() }
}
