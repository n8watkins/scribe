//! The Windows calls the shell shows and hides its window with. Slint
//! activates a window every time it shows it again (`spikes/slint-trial`,
//! RESULTS.md, surprise 1), so after the first show the window is shown and
//! hidden here, and it takes the focus only when the user asked for it.
//!
//! The only module of the crate that may use unsafe code.
#![allow(unsafe_code)]

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, MonitorFromRect, MonitorFromWindow,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetCursorPos, GetForegroundWindow, GetMessagePos, GetWindowLongPtrW,
    GetWindowPlacement, GetWindowRect, HWND_TOPMOST, IsIconic, IsWindowVisible, IsZoomed,
    MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW, STYLESTRUCT, SW_HIDE, SW_RESTORE,
    SW_SHOW, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    WINDOWPLACEMENT, WM_DPICHANGED, WM_NCDESTROY, WM_STYLECHANGING, WS_EX_APPWINDOW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

use crate::place::Rect;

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

/// The extended style bits the pill always has, and the one it never has.
const PILL_EX_ON: u32 = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
const PILL_EX_OFF: u32 = WS_EX_APPWINDOW;

/// The pill's extended style made from any other.
fn pill_ex_style(style: u32) -> u32 {
    (style | PILL_EX_ON) & !PILL_EX_OFF
}

/// The id of the pill's subclass (`SetWindowSubclass`).
const PILL_SUBCLASS: usize = 0x5343_5250;

/// Keeps the pill's extended style whatever else sets one: winit writes
/// the whole extended style again from its own flags whenever one of them
/// changes (`WindowFlags::apply_diff`), which dropped the tool window and
/// no-activate bits and put the pill in the taskbar. Every change of the
/// extended style passes through `WM_STYLECHANGING`, where it is corrected.
unsafe extern "system" fn keep_pill_style(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if message == WM_STYLECHANGING && wparam as i32 == GWL_EXSTYLE {
        // SAFETY: for WM_STYLECHANGING, `lparam` points to the STYLESTRUCT
        // Windows will apply once this returns.
        let change = unsafe { &mut *(lparam as *mut STYLESTRUCT) };
        let kept = pill_ex_style(change.styleNew);
        if kept != change.styleNew {
            log::debug!(
                "Kept the pill's style: {:#x} was asked for, {kept:#x} is set",
                change.styleNew
            );
        }
        change.styleNew = kept;
    }
    if message == WM_NCDESTROY {
        // SAFETY: the subclass was set on this window with this procedure and id.
        unsafe { RemoveWindowSubclass(hwnd, Some(keep_pill_style), PILL_SUBCLASS) };
    }
    // SAFETY: passes the message on to the window's own procedure.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// The pill's window style (`spikes/slint-trial`, RESULTS.md, "The pill"):
/// never in the taskbar or Alt+Tab (`WS_EX_TOOLWINDOW`, no
/// `WS_EX_APPWINDOW`), never activated by a click (`WS_EX_NOACTIVATE`),
/// always on top, and no Windows 11 rounding on top of the pill's own. The
/// style is kept from then on (`keep_pill_style`).
pub fn style_pill(window: Hwnd) {
    let corners: i32 = DWMWCP_DONOTROUND;
    // SAFETY: the handle is a live window of this process's UI thread, on
    // which this runs; `corners` outlives the call that reads it, whose size
    // is given; the subclass procedure lives as long as the program.
    unsafe {
        if SetWindowSubclass(window.raw(), Some(keep_pill_style), PILL_SUBCLASS, 0) == 0 {
            log::warn!("The pill's style cannot be kept: it was not subclassed");
        }
        let style = GetWindowLongPtrW(window.raw(), GWL_EXSTYLE);
        let wanted = pill_ex_style(style as u32) as isize;
        SetWindowLongPtrW(window.raw(), GWL_EXSTYLE, wanted);
        SetWindowPos(
            window.raw(),
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        DwmSetWindowAttribute(
            window.raw(),
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&raw const corners).cast(),
            size_of::<i32>() as u32,
        );
    }
}

/// The id of the main window's subclass (`SetWindowSubclass`).
const FRAME_SUBCLASS: usize = 0x5343_5246;

/// Where a key goes on its way in, for a proof run's `focus-report`: the
/// key messages a keyboard hook on the UI thread sees as the thread takes
/// them from its input queue (before the input method, which hooks the
/// thread too, can keep one), and those that reach the main window's
/// procedure. A key the hook sees but the window does not was kept inside
/// this thread; one neither sees never reached the thread.
pub mod keys {
    use std::sync::atomic::{AtomicU64, Ordering};
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, HC_ACTION, HC_NOREMOVE, SetWindowsHookExW, WH_KEYBOARD, WM_CHAR,
        WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    static HOOK_DOWN: AtomicU64 = AtomicU64::new(0);
    static HOOK_UP: AtomicU64 = AtomicU64::new(0);
    static HOOK_PEEKED: AtomicU64 = AtomicU64::new(0);
    static HOOK_LAST: AtomicU64 = AtomicU64::new(0);
    static WINDOW_DOWN: AtomicU64 = AtomicU64::new(0);
    static WINDOW_UP: AtomicU64 = AtomicU64::new(0);
    static WINDOW_CHAR: AtomicU64 = AtomicU64::new(0);

    pub(super) fn seen_by_window(message: u32) {
        let counter = match message {
            WM_KEYDOWN | WM_SYSKEYDOWN => &WINDOW_DOWN,
            WM_KEYUP | WM_SYSKEYUP => &WINDOW_UP,
            WM_CHAR => &WINDOW_CHAR,
            _ => return,
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 {
            // Bit 31 of the key's flags: the key is going up.
            let counter = if (lparam as u32) & 0x8000_0000 != 0 {
                &HOOK_UP
            } else {
                &HOOK_DOWN
            };
            counter.fetch_add(1, Ordering::Relaxed);
            HOOK_LAST.store(wparam as u64, Ordering::Relaxed);
        } else if code == HC_NOREMOVE as i32 {
            HOOK_PEEKED.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: passes the hook call on, as every hook must.
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }

    /// Hooks the calling thread's keyboard messages, once; a proof run only.
    pub fn watch_this_thread() {
        static SET: std::sync::Once = std::sync::Once::new();
        SET.call_once(|| {
            // SAFETY: a thread hook (no module) on the calling UI thread,
            // whose procedure lives as long as the program.
            let set = unsafe {
                SetWindowsHookExW(
                    WH_KEYBOARD,
                    Some(hook),
                    std::ptr::null_mut(),
                    GetCurrentThreadId(),
                )
            };
            if set.is_null() {
                log::warn!("Proof run: the keyboard hook could not be set");
            }
        });
    }

    /// One line: the hook's key presses, releases and looks without
    /// taking, the last key it saw, then the window's.
    pub fn report() -> String {
        let n = |c: &AtomicU64| c.load(Ordering::Relaxed);
        format!(
            "hook {} down, {} up, {} peeked, last key 0x{:x}; window {} keydown, {} keyup, {} char",
            n(&HOOK_DOWN),
            n(&HOOK_UP),
            n(&HOOK_PEEKED),
            n(&HOOK_LAST),
            n(&WINDOW_DOWN),
            n(&WINDOW_UP),
            n(&WINDOW_CHAR)
        )
    }
}

/// Whether this is Windows 11 or later (build 22000), where a frameless
/// window keeps a one-pixel top border for its shadow and rounded corners.
fn windows_11() -> bool {
    static BUILD: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *BUILD.get_or_init(|| {
        // SAFETY: OSVERSIONINFOW is plain data, valid when zeroed; its size
        // is set before the call, which fills it.
        unsafe {
            let mut info: windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW =
                std::mem::zeroed();
            info.dwOSVersionInfoSize = size_of_val(&info) as u32;
            if windows_sys::Wdk::System::SystemServices::RtlGetVersion(&raw mut info) == 0 {
                info.dwBuildNumber
            } else {
                0
            }
        }
    }) >= 22000
}

/// The invisible borders a frameless window with a shadow keeps around its
/// client area at `dpi`, as an ordinary window has them (left, top, right,
/// bottom): the resize frame on three sides, and on Windows 11 one pixel
/// (at 100%) on top, which Windows draws its border in. Tauri's tao does
/// the same (`calculate_insets_for_dpi`).
pub fn frame_insets(dpi: u32) -> (i32, i32, i32, i32) {
    use windows_sys::Win32::UI::HiDpi::GetSystemMetricsForDpi;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SM_CXPADDEDBORDER, SM_CXSIZEFRAME};
    // SAFETY: these take numbers and read system settings.
    let frame = unsafe {
        GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    };
    let top = if windows_11() {
        (dpi as f32 / 96.0).round() as i32
    } else {
        0
    };
    (frame, top, frame, frame)
}

/// The main monitor's DPI.
pub fn primary_dpi() -> u32 {
    // SAFETY: takes a point by value.
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
    // SAFETY: `monitor` came from Windows; both outputs outlive the call.
    let ok =
        unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut dpi_x, &raw mut dpi_y) };
    if ok == 0 && dpi_x > 0 { dpi_x } else { 96 }
}

/// Whether a taskbar that hides itself sits on `edge` (`ABE_*`) of the
/// screen.
fn autohide_taskbar_on(edge: u32) -> bool {
    use windows_sys::Win32::UI::Shell::{ABM_GETAUTOHIDEBAR, APPBARDATA, SHAppBarMessage};
    // SAFETY: APPBARDATA is plain data, valid when zeroed; the call reads
    // its size and edge.
    unsafe {
        let mut data: APPBARDATA = std::mem::zeroed();
        data.cbSize = size_of::<APPBARDATA>() as u32;
        data.uEdge = edge;
        SHAppBarMessage(ABM_GETAUTOHIDEBAR, &raw mut data) != 0
    }
}

/// The main window's frame: its client area is the window less invisible
/// borders (`frame_insets`), so Windows draws the shadow, the rounded
/// corners and the resize edges around it and every row and column of the
/// frame is shown; maximized, the client area is the monitor's work area,
/// one pixel short of a taskbar that hides itself so that it can still be
/// called up. This replaces winit's own handling of a frameless window with
/// a shadow, which moves the client area one pixel down and cuts its
/// bottom row off (the Stage 3 look proof saw the desktop show through
/// there). The minimum size is widened by the borders, since winit sizes
/// a frameless window as if it had none.
unsafe extern "system" fn frame_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    use windows_sys::Win32::UI::Shell::{ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MINMAXINFO, NCCALCSIZE_PARAMS, WM_GETMINMAXINFO, WM_NCCALCSIZE,
    };
    keys::seen_by_window(message);
    match message {
        WM_NCCALCSIZE => {
            // SAFETY: for WM_NCCALCSIZE, `lparam` is a RECT when `wparam` is
            // 0 and an NCCALCSIZE_PARAMS otherwise; its first rectangle is
            // the window's, to be made the client area's.
            let rect = unsafe {
                if wparam == 0 {
                    &mut *(lparam as *mut RECT)
                } else {
                    &mut (*(lparam as *mut NCCALCSIZE_PARAMS)).rgrc[0]
                }
            };
            // SAFETY: as `show_inactive`; `rect` outlives the call.
            let monitor_work = unsafe {
                if IsZoomed(hwnd) != 0 {
                    work_area(MonitorFromRect(rect, MONITOR_DEFAULTTONEAREST))
                } else {
                    None
                }
            };
            if let Some(work) = monitor_work {
                rect.left = work.x;
                rect.top = work.y;
                rect.right = work.x + work.w;
                rect.bottom = work.y + work.h;
                if autohide_taskbar_on(ABE_BOTTOM) {
                    rect.bottom -= 1;
                }
                if autohide_taskbar_on(ABE_TOP) {
                    rect.top += 1;
                }
                if autohide_taskbar_on(ABE_LEFT) {
                    rect.left += 1;
                }
                if autohide_taskbar_on(ABE_RIGHT) {
                    rect.right -= 1;
                }
            } else {
                // SAFETY: as `show_inactive`.
                let dpi = unsafe { GetDpiForWindow(hwnd) };
                let (left, top, right, bottom) = frame_insets(if dpi == 0 { 96 } else { dpi });
                rect.left += left;
                rect.top += top;
                rect.right -= right;
                rect.bottom -= bottom;
            }
            0
        }
        WM_GETMINMAXINFO => {
            // SAFETY: passes the message on; winit fills the minimum size.
            let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
            // SAFETY: as `show_inactive`.
            if unsafe { IsZoomed(hwnd) } == 0 {
                // SAFETY: as `show_inactive`.
                let dpi = unsafe { GetDpiForWindow(hwnd) };
                let (left, top, right, bottom) = frame_insets(if dpi == 0 { 96 } else { dpi });
                // SAFETY: for WM_GETMINMAXINFO, `lparam` points to the
                // MINMAXINFO Windows reads once this returns.
                let info = unsafe { &mut *(lparam as *mut MINMAXINFO) };
                info.ptMinTrackSize.x += left + right;
                info.ptMinTrackSize.y += top + bottom;
            }
            result
        }
        _ => {
            if message == WM_NCDESTROY {
                // SAFETY: the subclass was set on this window with this procedure and id.
                unsafe { RemoveWindowSubclass(hwnd, Some(frame_proc), FRAME_SUBCLASS) };
            }
            // SAFETY: passes the message on to the window's own procedure.
            unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
        }
    }
}

/// Gives the main window its frame (`frame_proc`) and has Windows work its
/// client area out again.
pub fn frame_window(window: Hwnd) {
    use windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOZORDER;
    // SAFETY: the handle is a live window of this process's UI thread, on
    // which this runs; the subclass procedure lives as long as the program.
    unsafe {
        if SetWindowSubclass(window.raw(), Some(frame_proc), FRAME_SUBCLASS, 0) == 0 {
            log::warn!("The main window's frame could not be set: it was not subclassed");
            return;
        }
        SetWindowPos(
            window.raw(),
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// The window's extended style, for the log.
pub fn ex_style(window: Hwnd) -> isize {
    // SAFETY: as `show_inactive`.
    unsafe { GetWindowLongPtrW(window.raw(), GWL_EXSTYLE) }
}

/// Moves and sizes in one call (physical pixels), topmost, never activating.
pub fn set_bounds(window: Hwnd, r: Rect) {
    // SAFETY: as `show_inactive`.
    unsafe {
        SetWindowPos(
            window.raw(),
            HWND_TOPMOST,
            r.x,
            r.y,
            r.w,
            r.h,
            SWP_NOACTIVATE,
        );
    }
}

/// Moves without sizing (physical pixels), topmost, never activating.
pub fn move_to(window: Hwnd, x: i32, y: i32) {
    // SAFETY: as `show_inactive`.
    unsafe {
        SetWindowPos(
            window.raw(),
            HWND_TOPMOST,
            x,
            y,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE,
        );
    }
}

/// The window's outer rectangle, in physical pixels.
pub fn bounds(window: Hwnd) -> Rect {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: as `show_inactive`; `r` is a valid RECT that outlives the call.
    unsafe {
        GetWindowRect(window.raw(), &raw mut r);
    }
    Rect {
        x: r.left,
        y: r.top,
        w: r.right - r.left,
        h: r.bottom - r.top,
    }
}

/// The scale of the monitor the window is on (1.0 at 96 DPI).
pub fn scale(window: Hwnd) -> f32 {
    // SAFETY: as `show_inactive`.
    let dpi = unsafe { GetDpiForWindow(window.raw()) };
    if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
}

/// Where the mouse is, in physical screen pixels.
pub fn cursor() -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: `p` is a valid POINT that outlives the call.
    unsafe {
        GetCursorPos(&raw mut p);
    }
    (p.x, p.y)
}

/// Where the mouse was when the message being handled was posted, in
/// physical screen pixels. A press or a move is handled a little after it
/// happened, and the live cursor may have moved on by then; this is where
/// the event itself took place.
pub fn message_pos() -> (i32, i32) {
    // SAFETY: no arguments; reads the calling thread's last message.
    let packed = unsafe { GetMessagePos() };
    // The low and high words are signed 16-bit coordinates (a monitor left
    // of or above the primary one is negative).
    (
        i32::from(packed as u16 as i16),
        i32::from((packed >> 16) as u16 as i16),
    )
}

fn monitor_rect(monitor: HMONITOR) -> Option<Rect> {
    // SAFETY: MONITORINFO is plain data, valid when zeroed.
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<MONITORINFO>() as u32;
    // SAFETY: `monitor` came from Windows; `info` is sized and outlives the call.
    if unsafe { GetMonitorInfoW(monitor, &raw mut info) } == 0 {
        return None;
    }
    let r = info.rcMonitor;
    Some(Rect {
        x: r.left,
        y: r.top,
        w: r.right - r.left,
        h: r.bottom - r.top,
    })
}

/// Every monitor's full rectangle (what Tauri's `availableMonitors` reports).
pub fn monitors() -> Vec<Rect> {
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
        // SAFETY: `data` is the `Vec` below, alive and not otherwise borrowed
        // while Windows calls back during `EnumDisplayMonitors`.
        let list = unsafe { &mut *(data as *mut Vec<Rect>) };
        if let Some(r) = monitor_rect(monitor) {
            list.push(r);
        }
        1
    }
    let mut list: Vec<Rect> = Vec::new();
    // SAFETY: the callback only runs during this call, while `list` lives.
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(each),
            (&raw mut list) as LPARAM,
        );
    }
    list
}

fn work_area(monitor: HMONITOR) -> Option<Rect> {
    // SAFETY: MONITORINFO is plain data, valid when zeroed.
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<MONITORINFO>() as u32;
    // SAFETY: `monitor` came from Windows; `info` is sized and outlives the call.
    if unsafe { GetMonitorInfoW(monitor, &raw mut info) } == 0 {
        return None;
    }
    let r = info.rcWork;
    Some(Rect {
        x: r.left,
        y: r.top,
        w: r.right - r.left,
        h: r.bottom - r.top,
    })
}

/// Every monitor's work area: the screen less the taskbar (physical pixels).
pub fn work_areas() -> Vec<Rect> {
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
        // SAFETY: `data` is the `Vec` below, alive and not otherwise borrowed
        // while Windows calls back during `EnumDisplayMonitors`.
        let list = unsafe { &mut *(data as *mut Vec<Rect>) };
        if let Some(r) = work_area(monitor) {
            list.push(r);
        }
        1
    }
    let mut list: Vec<Rect> = Vec::new();
    // SAFETY: the callback only runs during this call, while `list` lives.
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(each),
            (&raw mut list) as LPARAM,
        );
    }
    list
}

/// The main monitor's work area and its scale (1.0 at 96 DPI).
pub fn primary_work_area() -> Option<(Rect, f32)> {
    // SAFETY: takes a point by value.
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let area = work_area(monitor)?;
    let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
    // SAFETY: `monitor` came from Windows; both outputs outlive the call.
    let ok =
        unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut dpi_x, &raw mut dpi_y) };
    let scale = if ok == 0 && dpi_x > 0 {
        dpi_x as f32 / 96.0
    } else {
        1.0
    };
    Some((area, scale))
}

/// The user's double click: the most time between the two presses, and how
/// far apart (physical pixels) they may be.
pub fn double_click() -> (std::time::Duration, i32, i32) {
    // SAFETY: these take nothing and only read system settings.
    unsafe {
        let ms = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime();
        let w = windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows_sys::Win32::UI::WindowsAndMessaging::SM_CXDOUBLECLK,
        );
        let h = windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows_sys::Win32::UI::WindowsAndMessaging::SM_CYDOUBLECLK,
        );
        (std::time::Duration::from_millis(u64::from(ms)), w, h)
    }
}

/// Whether the window is maximized.
pub fn is_maximized(window: Hwnd) -> bool {
    // SAFETY: as `show_inactive`.
    unsafe { IsZoomed(window.raw()) != 0 }
}

/// Where the window is when it is neither maximized nor minimized, in
/// screen pixels: its rectangle now, or the one it goes back to.
pub fn normal_bounds(window: Hwnd) -> Rect {
    // SAFETY: as `show_inactive`.
    let resting = unsafe { IsZoomed(window.raw()) == 0 && IsIconic(window.raw()) == 0 };
    if resting {
        return bounds(window);
    }
    // SAFETY: WINDOWPLACEMENT is plain data, valid when zeroed.
    let mut placement: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
    placement.length = size_of::<WINDOWPLACEMENT>() as u32;
    // SAFETY: as `show_inactive`; `placement` is sized and outlives the call.
    if unsafe { GetWindowPlacement(window.raw(), &raw mut placement) } == 0 {
        return bounds(window);
    }
    let r = placement.rcNormalPosition;
    // `rcNormalPosition` is in workspace coordinates: the work area of the
    // window's monitor starts at 0, 0 there.
    // SAFETY: takes a handle and a flag.
    let monitor = unsafe { MonitorFromWindow(window.raw(), MONITOR_DEFAULTTONEAREST) };
    let (dx, dy) = match (monitor_rect(monitor), work_area(monitor)) {
        (Some(full), Some(work)) => (work.x - full.x, work.y - full.y),
        _ => (0, 0),
    };
    Rect {
        x: r.left + dx,
        y: r.top + dy,
        w: r.right - r.left,
        h: r.bottom - r.top,
    }
}

/// The primary monitor's rectangle (`currentMonitor` for a window that was
/// never placed).
pub fn primary_monitor() -> Option<Rect> {
    // SAFETY: takes a point by value.
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    monitor_rect(monitor)
}

/// A window, by its handle, as the owner of a system dialog (Words' file
/// picker), so the dialog sits over it and the window waits under it.
pub struct DialogParent(pub Hwnd);

impl slint::winit_030::winit::raw_window_handle::HasWindowHandle for DialogParent {
    fn window_handle(
        &self,
    ) -> Result<
        slint::winit_030::winit::raw_window_handle::WindowHandle<'_>,
        slint::winit_030::winit::raw_window_handle::HandleError,
    > {
        use slint::winit_030::winit::raw_window_handle::{
            HandleError, RawWindowHandle, Win32WindowHandle, WindowHandle,
        };
        let hwnd = std::num::NonZeroIsize::new(self.0.0).ok_or(HandleError::Unavailable)?;
        let raw = RawWindowHandle::Win32(Win32WindowHandle::new(hwnd));
        // SAFETY: the handle is the main window's, which outlives the
        // dialog's call (a closing window ends the dialog it owns first).
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

impl slint::winit_030::winit::raw_window_handle::HasDisplayHandle for DialogParent {
    fn display_handle(
        &self,
    ) -> Result<
        slint::winit_030::winit::raw_window_handle::DisplayHandle<'_>,
        slint::winit_030::winit::raw_window_handle::HandleError,
    > {
        Ok(slint::winit_030::winit::raw_window_handle::DisplayHandle::windows())
    }
}
