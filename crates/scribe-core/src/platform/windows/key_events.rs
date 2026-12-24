//! Whether any key moved, from Windows' raw input, so the keyboard watchers
//! (`crate::key_watch`) can rest while nobody touches the keyboard.
//!
//! A hidden window on a thread of its own is told of every key event in the
//! session (`RIDEV_INPUTSINK`). Windows posts these beside the ordinary
//! input: unlike a low-level keyboard hook nothing waits for this thread, so
//! it adds no delay to a game or any other program, and a registration
//! belongs to this process alone, so a game's own raw input is untouched.
//! Which key it was is never read.
//!
//! Two limits, both checked by [`hears_keys`] before a watcher rests:
//!
//! - A process has one window for raw keyboard input. winit and tao register
//!   theirs when their event loop is made, for device events neither shell
//!   uses; when that happens after this one, this one registers again.
//! - Windows may keep keys typed into an app that runs as administrator from
//!   a program that does not. The watchers look all the time in front of one,
//!   as they always did. The foreground hook (`super::foreground`) wakes them
//!   when the app in front changes.

use std::mem::size_of;
use std::sync::{
    atomic::{AtomicIsize, Ordering},
    Mutex, Once, PoisonError,
};
use std::thread;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HINSTANCE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::{
    GetRegisteredRawInputDevices, RegisterRawInputDevices, RAWINPUTDEVICE, RIDEV_INPUTSINK,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId,
    PostMessageW, HMENU, HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_INPUT,
};

use super::integrity_level;
use crate::key_watch::{Asking, KeyActivity, KEYS};

static ASKING: Asking = Asking::new();
static STARTED: Once = Once::new();
/// The window key events come to; 0 while there is none.
static WINDOW: AtomicIsize = AtomicIsize::new(0);

/// Asks the thread to register its window again.
const WM_REGISTER: u32 = WM_APP + 1;
/// What Windows' keyboard driver takes keys from, in raw input's words: the
/// generic desktop page's usages 6, a keyboard, and 7, a keypad of its own.
/// Raw input comes only from the usages asked for, attached yet or not.
const KEYBOARDS: [(u16, u16); 2] = [(1, 6), (1, 7)];

/// What the watchers rest on.
pub(crate) fn keys() -> &'static KeyActivity {
    &KEYS
}

/// Starts listening, once per process.
pub(crate) fn listen_for_keys() {
    STARTED.call_once(|| {
        let started = thread::Builder::new()
            .name("scribe-key-events".to_string())
            .spawn(run);
        if let Err(error) = started {
            log::warn!("Could not listen for key events; the hotkeys are polled: {error}");
        }
    });
}

/// Whether a key that moves now is told of ([`keys`]).
pub(crate) fn hears_keys() -> bool {
    let window = WINDOW.load(Ordering::SeqCst);
    if window == 0 {
        return false;
    }
    let window = HWND(window as *mut _);
    if !is_registered(window) {
        if ASKING.due() {
            // SAFETY: a message with no pointers in it; a window that is gone
            // only makes the call fail.
            let _ = unsafe { PostMessageW(window, WM_REGISTER, WPARAM(0), LPARAM(0)) };
        }
        return false;
    }
    !hidden_from_us()
}

fn run() {
    let window = match hidden_window() {
        Ok(window) => window,
        Err(error) => {
            log::warn!("Could not listen for key events; the hotkeys are polled: {error}");
            return;
        }
    };
    register(window);
    WINDOW.store(window.0 as isize, Ordering::SeqCst);
    let mut message = MSG::default();
    // SAFETY: a plain message loop on the window's own thread.
    while unsafe { GetMessageW(&mut message, HWND::default(), 0, 0) }.0 > 0 {
        match message.message {
            WM_INPUT => KEYS.note(),
            WM_REGISTER => register(window),
            _ => {}
        }
        // SAFETY: as above; the window's procedure frees a WM_INPUT's data.
        unsafe { DispatchMessageW(&message) };
    }
    WINDOW.store(0, Ordering::SeqCst);
}

/// A message-only window: never on screen, there to be sent messages.
fn hidden_window() -> windows::core::Result<HWND> {
    // SAFETY: a class Windows has; no pointer outlives the call.
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            HMENU::default(),
            HINSTANCE::default(),
            None,
        )
    }
}

fn register(window: HWND) {
    let devices = KEYBOARDS.map(|(page, usage)| RAWINPUTDEVICE {
        usUsagePage: page,
        usUsage: usage,
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: window,
    });
    // SAFETY: initialized entries, their size given, that outlive the call.
    let registered =
        unsafe { RegisterRawInputDevices(&devices, size_of::<RAWINPUTDEVICE>() as u32) };
    let first_refusal = ASKING.answered(registered.is_ok());
    if let (Err(error), true) = (registered, first_refusal) {
        log::warn!("Could not listen for key events; the hotkeys are polled: {error}");
    }
}

/// Whether all of this process's raw keyboard input still comes to `window`.
fn is_registered(window: HWND) -> bool {
    let mut devices = [RAWINPUTDEVICE::default(); 16];
    let mut count = devices.len() as u32;
    // SAFETY: room for `count` entries, whose size is given.
    let found = unsafe {
        GetRegisteredRawInputDevices(
            Some(devices.as_mut_ptr()),
            &mut count,
            size_of::<RAWINPUTDEVICE>() as u32,
        )
    };
    // u32::MAX: an error, or more devices than there is room for.
    let ours = devices.get(..found as usize).unwrap_or_default();
    KEYBOARDS.iter().all(|&keyboard| {
        ours.iter().any(|device| {
            (device.usUsagePage, device.usUsage) == keyboard && device.hwndTarget == window
        })
    })
}

/// Whether the app in front runs with more rights than Scribe, or that can't
/// be read. Remembered for the last process seen, as a watcher that cannot
/// rest asks at every look.
fn hidden_from_us() -> bool {
    static LAST: Mutex<(u32, bool)> = Mutex::new((0, false));
    let mut process_id = 0u32;
    // SAFETY: plain queries; no window in front leaves the id at 0.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process_id)) };
    if process_id == 0 {
        return false;
    }
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if last.0 != process_id {
        *last = (process_id, may_run_above_us(process_id));
    }
    last.1
}

fn may_run_above_us(process_id: u32) -> bool {
    // SAFETY: a query of this process and of one by its id, whose handle is
    // closed again.
    let (ours, theirs) = unsafe {
        let ours = integrity_level(GetCurrentProcess());
        let theirs = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id)
            .ok()
            .and_then(|process| {
                let level = integrity_level(process);
                let _ = CloseHandle(process);
                level
            });
        (ours, theirs)
    };
    match (ours, theirs) {
        (Some(ours), Some(theirs)) => theirs > ours,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key_watch::{watch, KEYS_IN_A_TEST};
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::time::{Duration, Instant};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
        KEYEVENTF_KEYUP, VIRTUAL_KEY,
    };

    /// F22, a key nothing on a runner uses.
    const KEY: VIRTUAL_KEY = VIRTUAL_KEY(0x85);

    fn send(flags: KEYBD_EVENT_FLAGS) {
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: KEY,
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        // SAFETY: one initialized input, its size given.
        let sent = unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
        assert_eq!(sent, 1, "Windows took the key");
    }

    /// Says it past the test harness, which hides what a passing test prints.
    fn say(line: &str) {
        let _ = writeln!(std::io::stderr(), "key watchers: {line}");
    }

    fn wait_for(what: &str, limit: Duration, right: impl Fn() -> bool) -> Duration {
        let start = Instant::now();
        while !right() {
            assert!(start.elapsed() < limit, "{what}: not in {limit:?}");
            thread::yield_now();
        }
        start.elapsed()
    }

    /// The two watchers on the real keyboard: how often they look at rest,
    /// as before (never resting) and now, and that a real key wakes them, is
    /// seen going down and coming up, and that they win the raw input back.
    /// It presses a key, so it runs on a GitHub-hosted machine only.
    #[test]
    fn the_watchers_rest_and_still_see_a_real_key() {
        if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true") {
            return;
        }
        let _alone = KEYS_IN_A_TEST
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        listen_for_keys();
        // Windows took both usages: only then is this true.
        wait_for("listening", Duration::from_secs(5), hears_keys);

        let stop = AtomicBool::new(false);
        let rests = AtomicBool::new(false);
        let looks = AtomicUsize::new(0);
        let down = AtomicBool::new(false);
        let other = AtomicIsize::new(0);
        let look = || {
            looks.fetch_add(1, Ordering::SeqCst);
            // SAFETY: takes a key's number.
            let is_down = (unsafe { GetAsyncKeyState(i32::from(KEY.0)) } as u16) & 0x8000 != 0;
            down.store(is_down, Ordering::SeqCst);
            is_down
        };
        let hears = || rests.load(Ordering::SeqCst) && hears_keys();
        let per_second = || {
            let before = looks.load(Ordering::SeqCst);
            thread::sleep(Duration::from_secs(4));
            (looks.load(Ordering::SeqCst) - before) as f64 / 4.0
        };
        thread::scope(|scope| {
            for interval in [10, 30] {
                let (stop, look, hears) = (&stop, &look, &hears);
                scope.spawn(move || {
                    watch(keys(), hears, Duration::from_millis(interval), stop, look)
                });
            }
            // The watchers must end even when a check below fails.
            let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let before = per_second();
                rests.store(true, Ordering::SeqCst);
                thread::sleep(Duration::from_secs(1));
                let after = per_second();
                say(&format!(
                    "{before:.1} looks a second before, {after:.1} at rest now"
                ));
                assert!(after <= 4.0, "{after} looks a second at rest");
                assert!(after * 5.0 < before, "{before} before, {after} now");

                let limit = Duration::from_millis(500);
                for round in 1..=3 {
                    send(KEYBD_EVENT_FLAGS(0));
                    let pressed = wait_for("the press", limit, || down.load(Ordering::SeqCst));
                    // Held past the time the watchers stay awake, with no
                    // repeat: a real keyboard may be told not to.
                    thread::sleep(Duration::from_millis(1_200));
                    assert!(down.load(Ordering::SeqCst), "still held");
                    send(KEYEVENTF_KEYUP);
                    let released = wait_for("the release", limit, || !down.load(Ordering::SeqCst));
                    say(&format!(
                        "round {round}: press seen after {pressed:?}, release after {released:?}"
                    ));
                    // Back at rest before the next press.
                    thread::sleep(Duration::from_millis(1_500));
                }

                // Another window of the process takes the raw input, as a
                // toolkit's event loop does when it is made later.
                scope.spawn(|| {
                    // Gone with its thread.
                    let window = hidden_window().expect("a window");
                    register(window);
                    other.store(window.0 as isize, Ordering::SeqCst);
                    thread::sleep(Duration::from_secs(4));
                });
                wait_for("the other window", Duration::from_secs(5), || {
                    other.load(Ordering::SeqCst) != 0
                });
                let back = wait_for("listening again", Duration::from_secs(3), || {
                    is_registered(HWND(WINDOW.load(Ordering::SeqCst) as *mut _))
                });
                say(&format!("won the key events back after {back:?}"));
            }));
            stop.store(true, Ordering::SeqCst);
            keys().note();
            if let Err(panic) = checked {
                send(KEYEVENTF_KEYUP);
                std::panic::resume_unwind(panic);
            }
        });
    }
}
