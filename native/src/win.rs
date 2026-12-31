//! The Windows calls the shell shows and hides its window with. Slint
//! activates a window every time it shows it again (`spikes/slint-trial`,
//! RESULTS.md, surprise 1), so after the first show the window is shown and
//! hidden here, and it takes the focus only when the user asked for it.
//!
//! The only module of the crate that may use unsafe code.
#![allow(unsafe_code)]

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, MonitorFromRect, MonitorFromWindow,
};
use windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetCursorPos, GetForegroundWindow, GetMessagePos, GetWindowLongPtrW,
    GetWindowPlacement, GetWindowRect, HWND_TOPMOST, IsIconic, IsWindowVisible, IsZoomed,
    MA_NOACTIVATE, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW, PA_NOACTIVATE,
    STYLESTRUCT, SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, WINDOWPLACEMENT, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_MOUSEACTIVATE, WM_NCDESTROY,
    WM_POINTERACTIVATE, WM_STYLECHANGING, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};

use crate::floating::next_out_of_the_way;
use crate::place::Rect;

/// Takes one lasting use of COM's multithreaded apartment, so COM stays
/// loaded in the process however its threads come and go (the engine's
/// `keep_com_loaded` says why). Never given back. The failing HRESULT when
/// Windows refuses.
pub fn hold_mta() -> Result<(), i32> {
    let mut cookie: windows_sys::Win32::System::Com::CO_MTA_USAGE_COOKIE = std::ptr::null_mut();
    // SAFETY: the out pointer is a valid local; the cookie is kept (never
    // decremented) on purpose.
    let result = unsafe { windows_sys::Win32::System::Com::CoIncrementMTAUsage(&mut cookie) };
    if result < 0 { Err(result) } else { Ok(()) }
}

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

/// The small windows over other apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Small {
    /// The dictation pill (`pill_window`).
    Pill = 0,
    /// The mark of all-day listening (`mark_window`). It is gone while a
    /// full-screen app is in front, so it always takes clicks.
    Mark = 1,
    /// The card with listening's question (`question_window`), as the mark.
    Question = 2,
}

impl Small {
    /// Which one a window's subclass was given as its data.
    fn of(data: usize) -> Self {
        [Self::Mark, Self::Question]
            .into_iter()
            .find(|small| *small as usize == data)
            .unwrap_or(Self::Pill)
    }
}

/// The extended style bits the pill always has, and the one it never has.
const PILL_EX_ON: u32 = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
const PILL_EX_OFF: u32 = WS_EX_APPWINDOW;
/// The bits that let every click and drag through the pill to the window
/// under it: Windows' hit testing skips a window that has both, whatever
/// process the window under it belongs to (what tao's and winit's "ignore
/// cursor events" set, and today's pill over a full-screen app).
const PILL_EX_PASS_THROUGH: u32 = WS_EX_TRANSPARENT | WS_EX_LAYERED;

/// The pill's extended style made from any other: a no-activate topmost
/// tool window, click-through or not (`app/src-tauri/src/pill_window.rs`,
/// `pill_ex_style`, the same bits).
fn pill_ex_style(style: u32, click_through: bool) -> u32 {
    let style = (style | PILL_EX_ON) & !PILL_EX_OFF;
    if click_through {
        style | PILL_EX_PASS_THROUGH
    } else {
        style & !PILL_EX_PASS_THROUGH
    }
}

/// Whether the pill lets clicks through now: a full-screen app was in front
/// when it was last decided (`set_click_through`). The style guard in
/// `pill_proc` keeps the bits to match.
static CLICK_THROUGH: AtomicBool = AtomicBool::new(false);
/// The pill's window, for the foreground watch (0 until it is made).
static PILL: AtomicIsize = AtomicIsize::new(0);
/// Whether the mark of all-day listening follows the app in front now.
static MARK_WATCHES: AtomicBool = AtomicBool::new(false);
/// The same for the card with its question.
static QUESTION_WATCHES: AtomicBool = AtomicBool::new(false);
/// Whether the foreground watch is installed (once, for the process).
static WATCHING: AtomicBool = AtomicBool::new(false);

/// Windows of the desktop and the taskbar, which cover a monitor without
/// being a full-screen app.
const SHELL_CLASSES: [&str; 4] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
];

/// Whether `window` covers all of `monitor`.
fn covers(window: &RECT, monitor: &RECT) -> bool {
    window.left <= monitor.left
        && window.top <= monitor.top
        && window.right >= monitor.right
        && window.bottom >= monitor.bottom
}

/// What the full-screen test reads of the window in front.
struct Front {
    /// It belongs to Scribe itself.
    ours: bool,
    /// Its window class.
    class: String,
    /// Its `GWL_STYLE`.
    style: u32,
    /// Its rectangle, and its monitor's (none when either is unknown).
    rects: Option<(RECT, RECT)>,
}

/// Whether the app in front runs in full screen, from what was read of it:
/// Windows' own answer that a Direct3D app runs in exclusive full screen
/// (`d3d_full_screen`), or a window of another app, not the desktop or the
/// taskbar, with no title bar, that covers its whole monitor (a borderless
/// full-screen game or a full-screen video). A maximized window keeps its
/// title bar and does not count. Today's `full_screen_in_front`, the same
/// test.
fn is_full_screen(d3d_full_screen: bool, front: Option<&Front>) -> bool {
    if d3d_full_screen {
        return true;
    }
    let Some(front) = front else { return false };
    if front.ours || SHELL_CLASSES.contains(&front.class.as_str()) {
        return false;
    }
    if front.style & WS_CAPTION == WS_CAPTION {
        return false;
    }
    front
        .rects
        .is_some_and(|(window, monitor)| covers(&window, &monitor))
}

/// Whether the app in front runs in full screen (`is_full_screen`).
fn full_screen_in_front() -> bool {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::Shell::{
        QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetClassNameW, GetWindowThreadProcessId,
    };
    let mut state = 0;
    // SAFETY: `state` is a valid out value that outlives the call.
    let d3d = unsafe { SHQueryUserNotificationState(&raw mut state) } >= 0
        && state == QUNS_RUNNING_D3D_FULL_SCREEN;
    if d3d {
        return true;
    }
    // SAFETY: takes no arguments.
    let front = unsafe { GetForegroundWindow() };
    if front.is_null() {
        return is_full_screen(false, None);
    }
    let mut process = 0u32;
    let mut class = [0u16; 64];
    let mut window = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: MONITORINFO is plain data, valid when zeroed.
    let mut monitor: MONITORINFO = unsafe { std::mem::zeroed() };
    monitor.cbSize = size_of::<MONITORINFO>() as u32;
    // SAFETY: `front` is a window handle from Windows (a stale one only makes
    // these calls fail); every out value is valid, sized and outlives its
    // call.
    let (ours, length, style, rects) = unsafe {
        GetWindowThreadProcessId(front, &raw mut process);
        let length = GetClassNameW(front, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        let style = GetWindowLongPtrW(front, GWL_STYLE) as u32;
        let rects = (GetWindowRect(front, &raw mut window) != 0
            && GetMonitorInfoW(
                MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST),
                &raw mut monitor,
            ) != 0)
            .then_some((window, monitor.rcMonitor));
        (process == GetCurrentProcessId(), length, style, rects)
    };
    is_full_screen(
        false,
        Some(&Front {
            ours,
            class: String::from_utf16_lossy(&class[..length]),
            style,
            rects,
        }),
    )
}

/// Whether the pill lets clicks through now (a full-screen app was in front
/// when it was last decided).
pub fn pill_click_through() -> bool {
    CLICK_THROUGH.load(Ordering::Relaxed)
}

/// Decides again whether the pill lets clicks through, for the app in front
/// now, and sets its whole style to match, topmost, without activating or
/// moving it. As today's app does (`apply_styles`), at every show (`show`:
/// it is put on top of the topmost windows again, as each show did before)
/// and at every foreground change while it is shown. A settle pass
/// (`only_on`) may only turn click-through on (`next_out_of_the_way`).
fn set_click_through(window: HWND, show: bool, only_on: bool) {
    use windows_sys::Win32::Graphics::Gdi::{RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, RedrawWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::SetLayeredWindowAttributes;
    let full_screen = full_screen_in_front();
    let click_through =
        next_out_of_the_way(CLICK_THROUGH.load(Ordering::Relaxed), full_screen, only_on);
    // SAFETY: takes no arguments.
    let front = unsafe { GetForegroundWindow() };
    log::debug!(
        "The pill looked at the window in front {:#x}{}: {}, so it {}",
        front as isize,
        if only_on { " (settle pass)" } else { "" },
        if full_screen {
            "full screen"
        } else {
            "not full screen"
        },
        if click_through {
            "lets clicks through"
        } else {
            "takes clicks"
        }
    );
    let flipped = CLICK_THROUGH.swap(click_through, Ordering::Relaxed) != click_through;
    if flipped {
        // The same words as today's app: the end-to-end run reads them.
        if click_through {
            log::info!("The pill lets clicks through: a full-screen app is in front");
        } else {
            log::info!("The pill takes clicks again: no full-screen app is in front");
        }
    }
    // SAFETY: the handle is the pill's, a live window of this process's UI
    // thread, on which this runs; RedrawWindow's null rectangle and region
    // mean the whole window; the other calls take no pointers.
    let layered_changed = unsafe {
        let current = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
        let wanted = pill_ex_style(current, click_through);
        if wanted != current {
            // `pill_proc` keeps the bits from here on, from `CLICK_THROUGH`.
            SetWindowLongPtrW(window, GWL_EXSTYLE, wanted as isize);
        }
        if click_through {
            // A window made layered is not drawn until its layered
            // attributes are set, and they go with the bit. No color key and
            // no alpha (flags 0): the pill keeps its own per-pixel
            // transparency, so its rounded corners still show the game
            // (GLFW's mouse passthrough does the same).
            SetLayeredWindowAttributes(window, 0, 255, 0);
        }
        if wanted != current || show {
            let frame = if wanted != current {
                SWP_FRAMECHANGED
            } else {
                0
            };
            SetWindowPos(
                window,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                frame | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        let layered_changed = (wanted ^ current) & WS_EX_LAYERED != 0;
        if layered_changed {
            // What was drawn does not survive the window becoming layered
            // or not again: all of it is painted anew.
            RedrawWindow(
                window,
                std::ptr::null(),
                std::ptr::null_mut(),
                RDW_INVALIDATE | RDW_FRAME | RDW_ERASE,
            );
        }
        layered_changed
    };
    if flipped || layered_changed {
        // Slint's software renderer draws only what changed since its last
        // frame, which would leave all but the waveform blank; and the
        // screen reader's hint follows the mode. On the next turn of the
        // event loop, out of whatever called this.
        slint::Timer::single_shot(std::time::Duration::ZERO, crate::pill_window::restyled);
    }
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
    if follow_app_in_front(false) {
        // A window is brought to the front before it has its final size and
        // style: a game just started, or one restored from the taskbar,
        // goes full screen a moment after it is activated. So both look
        // again twice, shortly after.
        for settle in SETTLE {
            slint::Timer::single_shot(settle, settle_pass);
        }
    }
}

/// Has the pill, while it is shown, the mark and the question's card decide
/// again for the app in front. `false` when none of them follows it now.
fn follow_app_in_front(only_on: bool) -> bool {
    let pill = PILL.load(Ordering::Relaxed) as HWND;
    // SAFETY: a handle of this process's UI thread, which this runs on (an
    // out-of-context hook calls back on the thread that set it, as a timer
    // of the event loop does); a stale one only makes the call fail.
    let pill = (!pill.is_null() && unsafe { IsWindowVisible(pill) } != 0).then_some(pill);
    if let Some(pill) = pill {
        set_click_through(pill, false, only_on);
    }
    let mark = MARK_WATCHES.load(Ordering::Relaxed);
    let question = QUESTION_WATCHES.load(Ordering::Relaxed);
    if mark || question {
        let full_screen = full_screen_in_front();
        if mark {
            crate::mark_window::app_in_front(full_screen, only_on);
        }
        if question {
            crate::question_window::app_in_front(full_screen, only_on);
        }
    }
    pill.is_some() || mark || question
}

/// When, after a foreground change, those windows look again.
const SETTLE: [std::time::Duration; 2] = [
    std::time::Duration::from_millis(400),
    std::time::Duration::from_millis(1500),
];

/// A settle pass: it may make the pill click-through, or hide the others,
/// never the other way (`next_out_of_the_way`).
fn settle_pass() {
    follow_app_in_front(true);
}

/// Follows foreground changes while the pill is shown or the mark has
/// something to show, on the UI thread's message loop (today's
/// `watch_foreground`).
fn watch_foreground() {
    use windows_sys::Win32::UI::Accessibility::SetWinEventHook;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT,
    };
    if WATCHING.swap(true, Ordering::Relaxed) {
        return;
    }
    // SAFETY: an out-of-context hook with a callback that lives as long as
    // the program, called on this (the UI) thread.
    let hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            std::ptr::null_mut(),
            Some(on_foreground_change),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    if hook.is_null() {
        log::warn!("Could not follow the app in front for the pill");
    }
}

/// Shows the pill where it is, without activating it, with its style for
/// the app in front: over a full-screen app it lets every click and drag
/// through to the app (the hotkey stops the dictation there); over any
/// other window it takes them. Decided again at each foreground change
/// while it is shown, and looked at twice more after it (`SETTLE`), which
/// may only turn click-through on (`next_out_of_the_way`).
///
/// The whole style is set again before every show, in case anything changed
/// it while the pill was hidden; `style_small` gave it its subclass and
/// corners once, when the window was made.
///
/// Not followed: an app that goes full screen, or leaves it, without the
/// foreground changing (Alt+Enter in a game, a video made full screen in
/// the browser in front), as in today's app; it is decided again at the
/// next show or foreground change (docs/PARITY.md).
pub fn show_pill(window: Hwnd) {
    PILL.store(window.raw() as isize, Ordering::Relaxed);
    watch_foreground();
    set_click_through(window.raw(), true, false);
    show_inactive(window);
}

/// Whether the mark of all-day listening is told of the app in front from
/// now on (`mark_window::app_in_front`), and whether that one is in full
/// screen now.
pub fn watch_for_mark(on: bool) -> bool {
    watch(&MARK_WATCHES, on)
}

/// The same for the card with its question (`question_window::app_in_front`),
/// which is there with the mark switched off too.
pub fn watch_for_question(on: bool) -> bool {
    watch(&QUESTION_WATCHES, on)
}

fn watch(watches: &AtomicBool, on: bool) -> bool {
    watches.store(on, Ordering::Relaxed);
    if on {
        watch_foreground();
    }
    on && full_screen_in_front()
}

/// Shows the mark or the question's card where it is, on top of the topmost
/// windows, without activating it.
pub fn show_on_top(window: Hwnd) {
    // SAFETY: as `show_inactive`.
    unsafe {
        SetWindowPos(
            window.raw(),
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
    show_inactive(window);
}

/// The id of the small windows' subclass (`SetWindowSubclass`).
const PILL_SUBCLASS: usize = 0x5343_5250;

/// The pill's window procedure, ahead of winit's, and the mark's and the
/// question card's (`data` says which, as [`Small`]); what is said of the pill
/// here goes for all three, except that only the pill ever lets clicks
/// through.
///
/// It keeps the pill's extended style whatever else sets one: winit writes
/// the whole extended style again from its own flags whenever one of them
/// changes (`WindowFlags::apply_diff`), which dropped the tool window and
/// no-activate bits and put the pill in the taskbar. Every change of the
/// extended style passes through `WM_STYLECHANGING`, where it is corrected,
/// the click-through bits included: they follow `CLICK_THROUGH`, which only
/// `set_click_through` changes.
///
/// And it answers a press with "do not activate". `WS_EX_NOACTIVATE` only
/// keeps a clicked window from becoming the foreground window: Windows still
/// asks it `WM_MOUSEACTIVATE`, winit leaves that to `DefWindowProc`, which
/// says `MA_ACTIVATE`, and the pill was then made its thread's active window
/// and keyboard focus (with a foreground event) on every click and at the
/// start of every drag, over a full-screen game too. `MA_NOACTIVATE` (and
/// `PA_NOACTIVATE` for a pen or a touch) leaves the activation alone and
/// still delivers the press, so the click stops the dictation and the drag
/// moves the pill as before, over a normal window. Over a full-screen app
/// the pill gets no press at all: it is click-through there (`show_pill`).
///
/// And it has the pill placed again when a monitor comes or goes, or the
/// resolution or the scaling changes (`pill_window::displays_changed`): on
/// the next turn of the event loop, after winit has handled the message. The
/// new scale the pill's own move brings, a drag's included, is not one.
unsafe extern "system" fn pill_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    let which = Small::of(data);
    if message == WM_MOUSEACTIVATE {
        return MA_NOACTIVATE as LRESULT;
    }
    if message == WM_POINTERACTIVATE {
        return PA_NOACTIVATE as LRESULT;
    }
    if message == WM_STYLECHANGING && wparam as i32 == GWL_EXSTYLE {
        // SAFETY: for WM_STYLECHANGING, `lparam` points to the STYLESTRUCT
        // Windows will apply once this returns.
        let change = unsafe { &mut *(lparam as *mut STYLESTRUCT) };
        let click_through = which == Small::Pill && CLICK_THROUGH.load(Ordering::Relaxed);
        let kept = pill_ex_style(change.styleNew, click_through);
        if kept != change.styleNew {
            log::debug!(
                "Kept the {which:?}'s style: {:#x} was asked for, {kept:#x} is set",
                change.styleNew
            );
        }
        change.styleNew = kept;
    }
    let (busy, displays_changed): (fn() -> bool, fn()) = match which {
        Small::Pill => (
            crate::pill_window::busy,
            crate::pill_window::displays_changed,
        ),
        Small::Mark => (
            crate::mark_window::busy,
            crate::mark_window::displays_changed,
        ),
        Small::Question => (
            crate::question_window::busy,
            crate::question_window::displays_changed,
        ),
    };
    if message == WM_DISPLAYCHANGE || (message == WM_DPICHANGED && !busy()) {
        // Fails only once the event loop is gone.
        let _ = slint::invoke_from_event_loop(displays_changed);
    }
    if message == WM_NCDESTROY {
        // SAFETY: the subclass was set on this window with this procedure and id.
        unsafe { RemoveWindowSubclass(hwnd, Some(pill_proc), PILL_SUBCLASS) };
    }
    // SAFETY: passes the message on to the window's own procedure.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// The pill's window style (`spikes/slint-trial`, RESULTS.md, "The pill"):
/// never in the taskbar or Alt+Tab (`WS_EX_TOOLWINDOW`, no
/// `WS_EX_APPWINDOW`), never the foreground window (`WS_EX_NOACTIVATE`)
/// and never activated by a press (`MA_NOACTIVATE`), always on top, and no
/// Windows 11 rounding on top of the pill's own. The style is kept from then
/// on (`pill_proc`); whether it lets clicks through is decided as it is
/// shown (`show_pill`). The mark and the question's card have the same style,
/// and always take them.
pub fn style_small(window: Hwnd, which: Small) {
    let click_through = which == Small::Pill && CLICK_THROUGH.load(Ordering::Relaxed);
    let corners: i32 = DWMWCP_DONOTROUND;
    // SAFETY: the handle is a live window of this process's UI thread, on
    // which this runs; `corners` outlives the call that reads it, whose size
    // is given; the subclass procedure lives as long as the program.
    unsafe {
        if SetWindowSubclass(window.raw(), Some(pill_proc), PILL_SUBCLASS, which as usize) == 0 {
            log::warn!(
                "The {which:?}'s style cannot be kept, nor a press kept from activating it: it was not subclassed"
            );
        }
        let style = GetWindowLongPtrW(window.raw(), GWL_EXSTYLE);
        let wanted = pill_ex_style(style as u32, click_through) as isize;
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

/// The id of the tray icon's window's subclass (`SetWindowSubclass`).
const TASKBAR_SUBCLASS: usize = 0x5343_5254;

/// A value of the user's registry that holds a number, `None` when it is not
/// there or is no number.
fn user_setting(key: &str, value: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let (key, value) = (wide(key), wide(value));
    let (mut number, mut size) = (0u32, size_of::<u32>() as u32);
    // SAFETY: both names are NUL-terminated UTF-16 that outlive the call;
    // the output is a u32 and `size` says so, and the flags let nothing but
    // a DWORD be written there.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut number).cast(),
            &raw mut size,
        )
    };
    (result == 0).then_some(number)
}

/// With a contrast theme on, whether its background is a light color (the
/// taskbar has that color then); `None` without one.
fn contrast_background_is_light() -> Option<bool> {
    use windows_sys::Win32::Graphics::Gdi::{COLOR_WINDOW, GetSysColor};
    use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW};
    // SAFETY: HIGHCONTRASTW is plain data, valid when zeroed; its size is
    // set before the call, which fills it.
    let on = unsafe {
        let mut contrast: HIGHCONTRASTW = std::mem::zeroed();
        contrast.cbSize = size_of::<HIGHCONTRASTW>() as u32;
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            (&raw mut contrast).cast(),
            0,
        ) != 0
            && contrast.dwFlags & HCF_HIGHCONTRASTON != 0
    };
    // SAFETY: takes a number and returns one.
    on.then(|| is_light(unsafe { GetSysColor(COLOR_WINDOW) }))
}

/// Whether a Windows color (0x00bbggrr) is a light one, as the eye sees it.
fn is_light(color: u32) -> bool {
    let [r, g, b, _] = color.to_le_bytes().map(u32::from);
    r * 299 + g * 587 + b * 114 > 127_500
}

/// What the taskbar asks of the tray icon now: the size of a small icon at
/// the main monitor's scale, where the notification area is, and whether the
/// taskbar is light. Windows keeps the taskbar's theme apart from the apps'
/// ("Choose your default Windows mode"); where it says nothing, as Windows
/// 10 did before it had the choice, the taskbar is dark. The mark is passed on.
pub fn taskbar_look(mark: scribe_core::ambient::shown::Mark) -> crate::tray_picture::Look {
    use windows_sys::Win32::UI::HiDpi::GetSystemMetricsForDpi;
    use windows_sys::Win32::UI::WindowsAndMessaging::SM_CXSMICON;
    // SAFETY: plain numbers in and out.
    let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, primary_dpi()) };
    let light = contrast_background_is_light().unwrap_or_else(|| {
        user_setting(
            r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "SystemUsesLightTheme",
        )
        .is_some_and(|light| light != 0)
    });
    crate::tray_picture::Look::new(size.max(0) as u32, light, mark)
}

/// The message a new taskbar sends every window (Explorer started again).
fn taskbar_created() -> u32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW;
    static MESSAGE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MESSAGE.get_or_init(|| {
        // SAFETY: a NUL-terminated literal.
        unsafe { RegisterWindowMessageW(windows_sys::w!("TaskbarCreated")) }
    })
}

/// Has the tray icon drawn again (`tray::taskbar_changed`) on the next turn
/// of the event loop, after Windows says that the theme, the colors, the
/// scale or the taskbar itself changed. Windows sends these to every
/// top-level window, shown or not, so nothing has to look at the registry
/// between them.
unsafe extern "system" fn taskbar_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WM_SETTINGCHANGE, WM_SYSCOLORCHANGE, WM_THEMECHANGED,
    };
    if matches!(
        message,
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED | WM_DISPLAYCHANGE | WM_DPICHANGED
    ) || message == taskbar_created()
    {
        // Fails only once the event loop is gone.
        let _ = slint::invoke_from_event_loop(crate::tray::taskbar_changed);
    }
    if message == WM_NCDESTROY {
        // SAFETY: the subclass was set on this window with this procedure and id.
        unsafe { RemoveWindowSubclass(hwnd, Some(taskbar_proc), TASKBAR_SUBCLASS) };
    }
    // SAFETY: passes the message on to the window's own procedure.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// Keeps the tray icon following the taskbar (`taskbar_proc`), on the icon's
/// own hidden window.
pub fn watch_taskbar(window: Hwnd) {
    // SAFETY: the handle is a live window of this process's UI thread, on
    // which this runs; the procedure lives as long as the program.
    if unsafe { SetWindowSubclass(window.raw(), Some(taskbar_proc), TASKBAR_SUBCLASS, 0) } == 0 {
        log::warn!("The tray icon cannot follow the taskbar's theme: it was not subclassed");
    }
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

/// The scale of the monitor nearest to a point (1.0 at 96 DPI).
pub fn scale_at((x, y): (i32, i32)) -> f32 {
    let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
    // SAFETY: takes a point by value; `monitor` came from Windows; both
    // outputs outlive the call.
    let ok = unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut dpi_x, &raw mut dpi_y)
    };
    if ok == 0 && dpi_x > 0 {
        dpi_x as f32 / 96.0
    } else {
        1.0
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{WS_POPUP, WS_VISIBLE};

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    const MONITOR: RECT = RECT {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1440,
    };

    /// A borderless window of another app over the whole monitor.
    fn game() -> Front {
        Front {
            ours: false,
            class: "RiotWindowClass".into(),
            style: WS_POPUP | WS_VISIBLE,
            rects: Some((MONITOR, MONITOR)),
        }
    }

    #[test]
    fn the_pill_is_a_no_activate_topmost_tool_window_off_the_taskbar() {
        for click_through in [false, true] {
            let style = pill_ex_style(WS_EX_APPWINDOW | WS_EX_TOPMOST, click_through);
            assert_ne!(style & WS_EX_NOACTIVATE, 0);
            assert_ne!(style & WS_EX_TOOLWINDOW, 0);
            assert_ne!(style & WS_EX_TOPMOST, 0);
            assert_eq!(style & WS_EX_APPWINDOW, 0);
        }
    }

    #[test]
    fn over_a_full_screen_app_the_pill_lets_clicks_through_and_takes_them_again_after() {
        let through = pill_ex_style(0, true);
        assert_ne!(through & WS_EX_TRANSPARENT, 0);
        assert_ne!(through & WS_EX_LAYERED, 0);
        let back = pill_ex_style(through, false);
        assert_eq!(back & (WS_EX_TRANSPARENT | WS_EX_LAYERED), 0);
        assert_ne!(back & WS_EX_NOACTIVATE, 0);
    }

    #[test]
    fn the_style_guard_keeps_the_click_through_bits_winit_drops() {
        // winit writes the extended style from its own flags, which know
        // nothing of the pass-through bits nor the tool window.
        let from_winit = WS_EX_APPWINDOW | WS_EX_TOPMOST;
        let kept = pill_ex_style(from_winit, true);
        assert_eq!(kept & PILL_EX_PASS_THROUGH, PILL_EX_PASS_THROUGH);
        assert_eq!(kept, pill_ex_style(kept, true));
        // And never adds them over a normal window.
        assert_eq!(
            pill_ex_style(from_winit | WS_EX_TRANSPARENT, false) & PILL_EX_PASS_THROUGH,
            0
        );
    }

    #[test]
    fn a_settle_pass_only_turns_click_through_on() {
        // A game that went full screen a moment after it came to the front.
        assert!(next_out_of_the_way(false, true, true));
        // A game in the middle of a mode switch looks, for a moment, not
        // full screen: a settle pass keeps the pill click-through.
        assert!(next_out_of_the_way(true, false, true));
        assert!(next_out_of_the_way(true, true, true));
        assert!(!next_out_of_the_way(false, false, true));
    }

    #[test]
    fn the_immediate_decision_turns_click_through_on_and_off() {
        // A foreground change or a show: leaving the game gives the mouse
        // back at once.
        assert!(!next_out_of_the_way(true, false, false));
        assert!(next_out_of_the_way(false, true, false));
        assert!(next_out_of_the_way(true, true, false));
        assert!(!next_out_of_the_way(false, false, false));
    }

    #[test]
    fn a_contrast_themes_background_is_light_or_dark_as_the_eye_sees_it() {
        assert!(is_light(0x00ff_ffff));
        assert!(!is_light(0x0000_0000));
        // Windows' "Desert", as 0x00bbggrr, and pure blue and pure green,
        // as bright as each other to a sum but not to the eye.
        assert!(is_light(0x00ef_faff));
        assert!(!is_light(0x00ff_0000));
        assert!(is_light(0x0000_ff00));
    }

    #[test]
    fn the_taskbar_look_is_a_size_the_icon_is_drawn_at() {
        assert!(crate::tray_picture::SIZES.contains(&taskbar_look(Default::default()).size));
    }

    #[test]
    fn a_window_covers_its_monitor_only_when_it_spans_all_of_it() {
        assert!(covers(&MONITOR, &MONITOR));
        // A maximized window's frame hangs over the edges; still covers.
        assert!(covers(&rect(-8, -8, 2568, 1448), &MONITOR));
        // Above the taskbar only.
        assert!(!covers(&rect(0, 0, 2560, 1392), &MONITOR));
    }

    #[test]
    fn a_borderless_window_over_its_whole_monitor_or_exclusive_direct3d_is_full_screen() {
        assert!(is_full_screen(false, Some(&game())));
        assert!(is_full_screen(true, None));
        assert!(is_full_screen(
            true,
            Some(&Front {
                rects: None,
                ..game()
            })
        ));
    }

    #[test]
    fn a_window_with_a_title_bar_the_desktop_the_taskbar_or_scribe_is_not_full_screen() {
        assert!(!is_full_screen(false, None));
        let maximized = Front {
            style: WS_CAPTION | WS_VISIBLE,
            rects: Some((rect(-8, -8, 2568, 1448), MONITOR)),
            ..game()
        };
        assert!(!is_full_screen(false, Some(&maximized)));
        for class in SHELL_CLASSES {
            let shell = Front {
                class: class.into(),
                ..game()
            };
            assert!(!is_full_screen(false, Some(&shell)), "{class}");
        }
        assert!(!is_full_screen(
            false,
            Some(&Front {
                ours: true,
                ..game()
            })
        ));
        let smaller = Front {
            rects: Some((rect(0, 0, 1280, 720), MONITOR)),
            ..game()
        };
        assert!(!is_full_screen(false, Some(&smaller)));
        assert!(!is_full_screen(
            false,
            Some(&Front {
                rects: None,
                ..game()
            })
        ));
    }
}
