//! The last window the user was in before one of Scribe's own came in front,
//! from Windows' foreground events: a stop made while Scribe's window is in
//! front (a click that activated the Tauri pill, the dashboard, the tray
//! menu) pastes there, and the paste's focus guard brings that same window
//! back (`super::ensure_foreign_focus`).
//!
//! The Z-order can't tell this: every always-on-top window (a browser's
//! picture-in-picture video) sits above every other, so walking down from
//! Scribe's always-on-top pill meets it before the app the user was in.
//!
//! One out-of-context `EVENT_SYSTEM_FOREGROUND` hook, on a thread of its own
//! with a message loop and nothing else: no polling, nothing loaded into other
//! processes, and the events of Scribe's own windows are not delivered at all
//! (`WINEVENT_SKIPOWNPROCESS`). Both shells also follow the foreground for
//! their pill, on their UI thread and only once the pill has shown, to restyle
//! it there; this one must run from the first dictation whether or not a pill
//! ever shows, and off the UI thread, so it is its own.

use std::{
    sync::{
        atomic::{AtomicIsize, Ordering},
        Once,
    },
    thread,
};

use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetForegroundWindow, GetMessageW, IsWindow, IsWindowVisible,
    EVENT_SYSTEM_FOREGROUND, MSG, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

/// The last foreground window the hook remembered
/// (`stop_target::remembered_by_the_hook`), as an HWND value; 0 for none.
static LAST: AtomicIsize = AtomicIsize::new(0);
static STARTED: Once = Once::new();

/// Starts following the foreground, once per process. Called when a
/// dictation starts; the window in front then is the first one remembered.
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
    remember(window);
}

fn remember(window: HWND) {
    if window.is_invalid() {
        return;
    }
    if super::super::remembered_by_the_hook(super::window_kind_of(window)) {
        LAST.store(window.0 as isize, Ordering::Relaxed);
    }
}

/// The window the hook remembers, while it is still open and shown.
pub fn last_window() -> Option<HWND> {
    let value = LAST.load(Ordering::Relaxed);
    if value == 0 {
        return None;
    }
    let window = HWND(value as *mut _);
    // SAFETY: plain queries; a closed window's handle just fails them.
    let open = unsafe { IsWindow(window).as_bool() && IsWindowVisible(window).as_bool() };
    open.then_some(window)
}
