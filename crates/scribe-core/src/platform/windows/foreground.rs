//! The last windows the user was in before one of Scribe's own came in front,
//! from Windows' foreground events: a stop made while Scribe's window is in
//! front (a click that activated the Tauri pill, the dashboard, the tray
//! menu) pastes there, and the paste's focus guard brings that same window
//! back (`super::window_behind_scribe`).
//!
//! The Z-order can't tell this: every always-on-top window (a browser's
//! picture-in-picture video) sits above every other, so walking down from
//! Scribe's always-on-top pill meets it before the app the user was in.
//!
//! One out-of-context `EVENT_SYSTEM_FOREGROUND` hook, on a thread of its own
//! with a message loop and nothing else: no polling, nothing loaded into other
//! processes, and the events of Scribe's own windows are not delivered at all
//! (`WINEVENT_SKIPOWNPROCESS`). It starts with the engine (`Core::new`), so it
//! has seen the app the user was in even when the first dictation is started
//! from Scribe's own window. Both shells also follow the foreground for their
//! pill, on their UI thread and only once the pill has shown, to restyle it
//! there; this one must run from the start whether or not a pill ever shows,
//! and off the UI thread, so it is its own.
//!
//! It keeps the last few windows (`RecentWindows`), each with its process:
//! app windows and the desktop, never the taskbar, the shell's switchers
//! (Alt+Tab, Task View), Start or Search. When one is read back, it must be
//! one a paste could go to by then (an app window that is shown, titled, not
//! a tool window, not cloaked and not minimized, or the desktop) and still
//! belong to the same process, or the one before it answers.

use std::{
    sync::{Mutex, Once, PoisonError},
    thread,
};

use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId,
    EVENT_SYSTEM_FOREGROUND, MSG, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

use super::super::{remembered_by_the_hook, RecentWindows, Remembered, WindowId};

static RECENT: Mutex<RecentWindows> = Mutex::new(RecentWindows::new());
static STARTED: Once = Once::new();

/// Starts following the foreground, once per process. The window in front
/// then is the first one remembered.
pub fn follow() {
    STARTED.call_once(|| {
        remember(unsafe { GetForegroundWindow() });
        let started = thread::Builder::new()
            .name("scribe-foreground".to_string())
            .spawn(run);
        if let Err(error) = started {
            log::warn!("Could not follow the app in front: {error}");
        }
    });
}

fn run() {
    // SAFETY: an out-of-context hook whose callback lives as long as the
    // program; its events come to this thread's message loop below.
    let hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            HMODULE::default(),
            Some(on_foreground_change),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    if hook.is_invalid() {
        log::warn!("Could not follow the app in front for the paste");
        return;
    }
    let mut message = MSG::default();
    // SAFETY: a plain message loop on this thread.
    while unsafe { GetMessageW(&mut message, HWND::default(), 0, 0) }.as_bool() {
        unsafe { DispatchMessageW(&message) };
    }
}

unsafe extern "system" fn on_foreground_change(
    _hook: HWINEVENTHOOK,
    _event: u32,
    window: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    // Whether the keyboard watchers may rest depends on the app in front.
    super::keys().note();
    remember(window);
}

fn process_of(window: HWND) -> u32 {
    let mut process_id = 0u32;
    // SAFETY: a plain query; a closed window's handle leaves it at 0.
    unsafe { GetWindowThreadProcessId(window, Some(&mut process_id)) };
    process_id
}

fn remember(window: HWND) {
    if window.is_invalid() {
        return;
    }
    // Only what a window is, not yet how it looks: a window is often
    // activated a moment before it is shown or titled, and checking that
    // here would lose it for good. `last_window` checks the rest when it reads
    // a window back.
    let process_id = process_of(window);
    if process_id == 0 || !remembered_by_the_hook(super::window_kind_of(window)) {
        return;
    }
    RECENT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remember(Remembered {
            window: window.0 as WindowId,
            process_id,
        });
}

/// The newest remembered window that still fits and still belongs to the
/// process it did then (a closed window's handle can come back for another).
pub fn last_window() -> Option<HWND> {
    let recent = RECENT.lock().unwrap_or_else(PoisonError::into_inner);
    recent
        .newest(|kept| {
            let window = HWND(kept.window as *mut _);
            process_of(window) == kept.process_id && super::fits_behind_scribe(window)
        })
        .map(|kept| HWND(kept.window as *mut _))
}
