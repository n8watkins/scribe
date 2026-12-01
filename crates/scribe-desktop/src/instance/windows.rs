//! The Windows guard: a named mutex and a hidden window that receives
//! `WM_COPYDATA`, as `tauri-plugin-single-instance` 2.5.5 does it
//! (`platform_impl/windows.rs`).
//!
//! - the names are `<identifier>-sim` (mutex), `<identifier>-sic` (window
//!   class) and `<identifier>-siw` (window name) (`:88`-`:100`);
//! - the first copy holds the mutex and a window with the plugin's styles
//!   (not activated, transparent, layered, a tool window, so it never shows in
//!   the taskbar) (`:237`-`:294`);
//! - a copy that finds the mutex taken polls for the window, 40 times 25 ms,
//!   lets the first copy take the foreground (`AllowSetForegroundWindow`) and
//!   sends `WM_COPYDATA` with `dwData` 1543 and the data cwd then each
//!   argument, every one after a NUL, with nothing after (`:96`-`:160`);
//! - the receiver also accepts `dwData` 1542, the legacy form of older plugin
//!   versions, with the same fields separated by `|` and cut at the first NUL
//!   (`:30`-`:34`, `:197`-`:226`); any other `dwData` is refused;
//! - the message is sent with `SendMessageTimeoutW`, ten seconds, so the
//!   sender knows the first copy took it before it exits.
//!
//! What differs: the plugin creates the window on the thread that runs
//! Tauri's event loop, which pumps its messages. This copy runs the guard
//! before Tauri exists, so the window lives on a thread of its own with its
//! own message loop, and the handler runs there.

use std::{
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    sync::{mpsc, Mutex},
    thread::{self, JoinHandle},
};

use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, HWND, LPARAM,
        LRESULT, WPARAM,
    },
    System::{
        DataExchange::COPYDATASTRUCT,
        LibraryLoader::GetModuleHandleW,
        Threading::{CreateMutexW, GetCurrentThreadId, ReleaseMutex},
    },
    UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        FindWindowW, GetMessageW, GetWindowThreadProcessId, PostThreadMessageW, RegisterClassExW,
        SendMessageTimeoutW, SetWindowLongPtrW, TranslateMessage, UnregisterClassW, CREATESTRUCTW,
        GWLP_USERDATA, GWL_STYLE, MSG, SMTO_NORMAL, WM_COPYDATA, WM_CREATE, WM_DESTROY, WM_QUIT,
        WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
        WS_OVERLAPPED, WS_POPUP, WS_VISIBLE,
    },
};

use super::{deliver, Callback, Claim, SecondLaunch};

/// `dwData` of the legacy payload: cwd and arguments joined by `|`
/// (`platform_impl/windows.rs:39`-`:42`).
const DATA_LEGACY: usize = 1542;
/// `dwData` of the payload: cwd and arguments, each argument after a NUL
/// (`:43`-`:44`).
const DATA_NUL: usize = 1543;

/// How long a later copy waits for the first one to take its arguments.
const FORWARD_TIMEOUT_MS: u32 = 10_000;

/// The mutex, window class and window names for `identifier`.
fn names(identifier: &str) -> (Vec<u16>, Vec<u16>, Vec<u16>) {
    (
        wide(&format!("{identifier}-sim")),
        wide(&format!("{identifier}-sic")),
        wide(&format!("{identifier}-siw")),
    )
}

fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(Some(0)).collect()
}

/// The bytes a later copy sends: the working directory, then every argument
/// after a NUL (`:130`-`:139`).
fn encode(launch: &SecondLaunch) -> Vec<u8> {
    let mut data = launch.cwd.clone();
    for arg in &launch.args {
        data.push('\0');
        data.push_str(arg);
    }
    data.into_bytes()
}

/// The launch a message holds, or `None` for a `dwData` that is not the
/// plugin's (`:207`-`:231`). The legacy form ends at its first NUL; the other
/// form does not, because a NUL there is followed by an empty last argument.
fn decode(data_kind: usize, bytes: &[u8]) -> Option<SecondLaunch> {
    let separator = match data_kind {
        DATA_NUL => '\0',
        DATA_LEGACY => '|',
        _ => return None,
    };
    let bytes = if separator == '|' {
        bytes.split(|byte| *byte == 0).next().unwrap_or_default()
    } else {
        bytes
    };
    let text = String::from_utf8_lossy(bytes);
    let mut parts = text.split(separator);
    let cwd = parts.next().unwrap_or_default().to_string();
    Some(SecondLaunch {
        args: parts.map(str::to_string).collect(),
        cwd,
    })
}

/// What the window procedure reaches through `GWLP_USERDATA`.
struct UserData {
    on_second: Mutex<Callback>,
}

/// The mutex, and the thread that owns the window and pumps its messages.
/// Dropping it ends the thread (which destroys the window) and releases the
/// mutex.
pub(super) struct Lock {
    mutex: isize,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        unsafe {
            // Fails when this is not the thread that created the mutex; the
            // handle closing releases it either way.
            ReleaseMutex(self.mutex as _);
            CloseHandle(self.mutex as _);
        }
    }
}

pub(super) fn claim(
    identifier: &str,
    on_second: Callback,
    this_launch: &SecondLaunch,
) -> Claim<Lock> {
    let (mutex_name, class_name, window_name) = names(identifier);
    let mutex = unsafe { CreateMutexW(std::ptr::null(), true.into(), mutex_name.as_ptr()) };
    let error = unsafe { GetLastError() };
    if mutex.is_null() {
        // The name exists but this process may not open it: a copy runs under
        // another account or integrity level. That is a running copy, not a
        // reason to start a second full one beside it.
        if error == ERROR_ACCESS_DENIED {
            return forwarded(forward(&class_name, &window_name, this_launch));
        }
        // Anything else: the plugin goes on without a lock too.
        log::warn!(
            "single-instance: could not create the mutex (error {error}), launching normally"
        );
        return Claim::Unavailable;
    }

    if error == ERROR_ALREADY_EXISTS {
        unsafe { CloseHandle(mutex) };
        return forwarded(forward(&class_name, &window_name, this_launch));
    }

    let (ready_sender, ready) = mpsc::channel();
    let user_data = Box::new(UserData {
        on_second: Mutex::new(on_second),
    });
    let spawned = thread::Builder::new()
        .name("single-instance".into())
        .spawn(move || run_window(&class_name, &window_name, user_data, &ready_sender));
    let started = match spawned {
        Ok(thread) => ready.recv().ok().map(|result| (thread, result)),
        Err(error) => {
            log::error!("single-instance: could not start the message thread: {error}");
            None
        }
    };
    match started {
        Some((thread, Ok(thread_id))) => Claim::First(Lock {
            mutex: mutex as isize,
            thread_id,
            thread: Some(thread),
        }),
        other => {
            if let Some((thread, Err(()))) = other {
                let _ = thread.join();
            }
            log::error!("single-instance: could not create the message window, launching normally");
            unsafe {
                ReleaseMutex(mutex);
                CloseHandle(mutex);
            }
            Claim::Unavailable
        }
    }
}

fn forwarded(result: Result<(), String>) -> Claim<Lock> {
    match result {
        Ok(()) => Claim::Forwarded,
        Err(reason) => Claim::ForwardFailed(reason),
    }
}

/// Sends this copy's command line to the window of the copy that holds the
/// mutex (`:105`-`:168`). This copy exits either way, as the plugin's does,
/// rather than run beside a first copy it could not reach; an `Err` says why,
/// so the exit can be a failure and the log truthful.
fn forward(class_name: &[u16], window_name: &[u16], launch: &SecondLaunch) -> Result<(), String> {
    unsafe {
        // Copies that start together: the first has the mutex before its
        // window exists, so wait for the window a moment.
        let mut hwnd: HWND = std::ptr::null_mut();
        for _ in 0..40 {
            hwnd = FindWindowW(class_name.as_ptr(), window_name.as_ptr());
            if !hwnd.is_null() {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(25));
        }
        if hwnd.is_null() {
            return Err("found the running copy's mutex, but not its window within 1000 ms".into());
        }

        // Windows lets a process bring a window to the front, but not the
        // running copy; hand that right over before this copy exits, so
        // focusing a window from the handler works.
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != 0 {
            AllowSetForegroundWindow(pid);
        }

        let bytes = encode(launch);
        let data = COPYDATASTRUCT {
            dwData: DATA_NUL,
            cbData: bytes.len() as _,
            lpData: bytes.as_ptr() as _,
        };
        let sent = SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            0,
            &data as *const _ as _,
            SMTO_NORMAL,
            FORWARD_TIMEOUT_MS,
            std::ptr::null_mut(),
        );
        if sent == 0 {
            return Err(format!(
                "the running copy did not take this launch within {FORWARD_TIMEOUT_MS} ms (error {})",
                GetLastError()
            ));
        }
        Ok(())
    }
}

/// Makes the process per-monitor DPI aware (V2) before this guard's window
/// exists, which is the awareness Tauri's window library sets when its event
/// loop starts. The guard runs earlier than that, and a window of an unaware
/// process would be scaled up blurry on a scaled display; asking first
/// leaves nothing to the order. The library's own request afterwards fails
/// harmlessly with the same result. A manifest that declares an awareness
/// wins, and then this fails the same way.
fn become_per_monitor_dpi_aware() {
    use windows_sys::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

/// The message thread: creates the window, says so, and pumps messages until
/// the lock's `WM_QUIT`.
fn run_window(
    class_name: &[u16],
    window_name: &[u16],
    user_data: Box<UserData>,
    ready: &mpsc::Sender<Result<u32, ()>>,
) {
    become_per_monitor_dpi_aware();
    let user_data = Box::into_raw(user_data);
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(window_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: std::ptr::null_mut(),
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    let hwnd = unsafe {
        RegisterClassExW(&class);
        let hwnd = CreateWindowExW(
            // A tool window never shows in the taskbar. Without the style it
            // can turn up there hours later (the plugin's note,
            // `:271`-`:280`).
            WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            window_name.as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            user_data as _,
        );
        if !hwnd.is_null() {
            // Technically visible, as the plugin makes it; the layered style
            // keeps it from being drawn.
            SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_VISIBLE | WS_POPUP) as isize);
        }
        hwnd
    };
    if hwnd.is_null() {
        // The window procedure never ran WM_CREATE for it, or already freed it.
        let _ = ready.send(Err(()));
        return;
    }
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));

    let mut message: MSG = unsafe { std::mem::zeroed() };
    while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    unsafe {
        DestroyWindow(hwnd);
        UnregisterClassW(class_name.as_ptr(), instance);
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CREATE => {
            let create = unsafe { &*(lparam as *const CREATESTRUCTW) };
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            }
            0
        }
        WM_COPYDATA => {
            let user_data = unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(hwnd, GWLP_USERDATA)
            } as *const UserData;
            let copy = unsafe { &*(lparam as *const COPYDATASTRUCT) };
            let bytes = if copy.lpData.is_null() {
                &[][..]
            } else {
                unsafe {
                    std::slice::from_raw_parts(copy.lpData as *const u8, copy.cbData as usize)
                }
            };
            let Some(launch) = decode(copy.dwData, bytes) else {
                return 1;
            };
            if let Some(user_data) = unsafe { user_data.as_ref() } {
                match user_data.on_second.lock() {
                    Ok(on_second) => deliver(&on_second, launch),
                    Err(poisoned) => deliver(&poisoned.into_inner(), launch),
                }
            }
            1
        }
        WM_DESTROY => {
            let user_data = unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(hwnd, GWLP_USERDATA)
            } as *mut UserData;
            if !user_data.is_null() {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(user_data));
                }
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{mpsc, Arc, Barrier},
        time::Duration,
    };

    use super::*;

    fn test_identifier(name: &str) -> String {
        format!("scribe-test-{}-{name}", std::process::id())
    }

    fn launch(cwd: &str, args: &[&str]) -> SecondLaunch {
        SecondLaunch {
            args: args.iter().map(|arg| arg.to_string()).collect(),
            cwd: cwd.to_string(),
        }
    }

    fn collecting() -> (Callback, mpsc::Receiver<SecondLaunch>) {
        let (sender, receiver) = mpsc::channel();
        (
            Box::new(move |launch| {
                let _ = sender.send(launch);
            }),
            receiver,
        )
    }

    fn first(claim: Claim<Lock>) -> Lock {
        match claim {
            Claim::First(lock) => lock,
            Claim::Unavailable => panic!("the guard was unavailable"),
            _ => panic!("the guard forwarded; expected the first copy"),
        }
    }

    /// The plugin's names (`platform_impl/windows.rs:88`-`:100`).
    #[test]
    fn the_names_are_the_plugins() {
        let (mutex, class, window) = names("com.natkins.scribe.dev");
        let text = |wide: Vec<u16>| String::from_utf16(&wide[..wide.len() - 1]).unwrap();
        assert_eq!(text(mutex), "com.natkins.scribe.dev-sim");
        assert_eq!(text(class), "com.natkins.scribe.dev-sic");
        assert_eq!(text(window), "com.natkins.scribe.dev-siw");
    }

    /// The plugin's payload (`:130`-`:146`) and both forms it accepts
    /// (`:207`-`:231`).
    #[test]
    fn the_payload_is_the_plugins_payload() {
        let sent = launch("C:\\work", &["Scribe Dev.exe", "toggle", "", "a|b"]);
        assert_eq!(
            encode(&sent),
            b"C:\\work\0Scribe Dev.exe\0toggle\0\0a|b".to_vec()
        );
        assert_eq!(decode(DATA_NUL, &encode(&sent)), Some(sent));
        // The legacy form: `|` between fields, a NUL terminator ignored.
        assert_eq!(
            decode(DATA_LEGACY, b"C:\\work|Scribe.exe|toggle\0"),
            Some(launch("C:\\work", &["Scribe.exe", "toggle"]))
        );
        // A NUL before an empty last argument is kept in the current form.
        assert_eq!(
            decode(DATA_NUL, b"C:\\work\0Scribe.exe\0"),
            Some(launch("C:\\work", &["Scribe.exe", ""]))
        );
        assert_eq!(decode(7, b"anything"), None);
    }

    #[test]
    fn a_second_copy_forwards_its_command_line_exactly() {
        let identifier = test_identifier("forward");
        let (callback, received) = collecting();
        let _lock = first(claim(&identifier, callback, &launch("C:\\", &["first"])));

        let sent = launch(
            "C:\\a folder\\with \"quotes\" and ünïcödé 日本語",
            &[
                "C:\\Program Files\\Scribe\\Scribe.exe",
                "toggle",
                "two words",
                "\"quoted\"",
                "",
                "日本語 ünï",
                "--flag=a|b",
            ],
        );
        let (second_callback, none) = collecting();
        assert!(matches!(
            claim(&identifier, second_callback, &sent),
            Claim::Forwarded
        ));
        assert_eq!(received.recv_timeout(Duration::from_secs(5)).unwrap(), sent);
        assert!(none.try_recv().is_err(), "the second copy must not serve");
    }

    /// A sender that is not this code: the plugin's own message, built by
    /// hand and sent to the window by name.
    #[test]
    fn the_plugins_message_reaches_the_receiver() {
        let identifier = test_identifier("plugin-message");
        let (callback, received) = collecting();
        let _lock = first(claim(&identifier, callback, &launch("C:\\", &["first"])));
        let (_, class, window) = names(&identifier);
        for (kind, data, expected) in [
            (
                DATA_NUL,
                b"C:\\work\0Scribe.exe\0hold-start".to_vec(),
                launch("C:\\work", &["Scribe.exe", "hold-start"]),
            ),
            (
                DATA_LEGACY,
                b"C:\\work|Scribe.exe|cancel\0".to_vec(),
                launch("C:\\work", &["Scribe.exe", "cancel"]),
            ),
        ] {
            unsafe {
                let hwnd = FindWindowW(class.as_ptr(), window.as_ptr());
                assert!(
                    !hwnd.is_null(),
                    "the window is named as the plugin names it"
                );
                let copy = COPYDATASTRUCT {
                    dwData: kind,
                    cbData: data.len() as _,
                    lpData: data.as_ptr() as _,
                };
                let sent = SendMessageTimeoutW(
                    hwnd,
                    WM_COPYDATA,
                    0,
                    &copy as *const _ as _,
                    SMTO_NORMAL,
                    5_000,
                    std::ptr::null_mut(),
                );
                assert_ne!(sent, 0);
            }
            assert_eq!(
                received.recv_timeout(Duration::from_secs(5)).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn copies_starting_together_end_with_one_first_copy() {
        let identifier = test_identifier("race");
        let copies = 8;
        let barrier = Arc::new(Barrier::new(copies));
        let handles: Vec<_> = (0..copies)
            .map(|index| {
                let identifier = identifier.clone();
                let barrier = barrier.clone();
                thread::spawn(move || {
                    let (callback, _received) = collecting();
                    barrier.wait();
                    let claim = claim(
                        &identifier,
                        callback,
                        &launch("C:\\", &["copy", &index.to_string()]),
                    );
                    barrier.wait();
                    claim
                })
            })
            .collect();
        let claims: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let firsts = claims
            .iter()
            .filter(|c| matches!(c, Claim::First(_)))
            .count();
        let forwarded = claims
            .iter()
            .filter(|c| matches!(c, Claim::Forwarded))
            .count();
        assert_eq!((firsts, forwarded), (1, copies - 1));
    }

    /// Whether `hwnd` is per-monitor DPI aware (V2): the awareness every Scribe
    /// window must have, or Windows scales it up blurry on a scaled display.
    fn window_is_per_monitor_v2(hwnd: HWND) -> bool {
        use windows_sys::Win32::UI::HiDpi::{
            AreDpiAwarenessContextsEqual, GetWindowDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        };
        unsafe {
            AreDpiAwarenessContextsEqual(
                GetWindowDpiAwarenessContext(hwnd),
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            ) != 0
        }
    }

    /// The guard runs before Tauri's event loop, which is what makes the
    /// process per-monitor DPI aware; its window must not decide otherwise.
    #[test]
    fn the_guard_window_is_per_monitor_dpi_aware() {
        let identifier = test_identifier("dpi");
        let (callback, _received) = collecting();
        let _lock = first(claim(&identifier, callback, &launch("C:\\", &["a"])));
        let (_, class, window) = names(&identifier);
        let hwnd = unsafe { FindWindowW(class.as_ptr(), window.as_ptr()) };
        assert!(!hwnd.is_null());
        assert!(
            window_is_per_monitor_v2(hwnd),
            "the guard's window is not per-monitor DPI aware (V2)"
        );
    }

    /// A mutex nobody serves (its owner has no window): the launch cannot be
    /// handed over, and that is reported, not taken for a success.
    #[test]
    fn a_copy_that_cannot_be_reached_is_a_failed_forward() {
        let identifier = test_identifier("unreachable");
        let (mutex_name, _, _) = names(&identifier);
        let held = unsafe { CreateMutexW(std::ptr::null(), true.into(), mutex_name.as_ptr()) };
        assert!(!held.is_null());
        let (callback, _received) = collecting();
        let outcome = claim(&identifier, callback, &launch("C:\\", &["a"]));
        unsafe { CloseHandle(held) };
        match outcome {
            Claim::ForwardFailed(reason) => assert!(reason.contains("window"), "{reason}"),
            Claim::Forwarded => panic!("reported a forward that never happened"),
            _ => panic!("expected a failed forward"),
        }
    }

    #[test]
    fn dropping_the_guard_lets_the_next_copy_be_first() {
        let identifier = test_identifier("release");
        let (callback, _received) = collecting();
        let lock = first(claim(&identifier, callback, &launch("C:\\", &["a"])));
        drop(lock);
        let (callback, _received) = collecting();
        let _again = first(claim(&identifier, callback, &launch("C:\\", &["b"])));
    }
}
