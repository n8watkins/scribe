//! Windows: a thread of the service's own, with a message loop, owns the
//! manager.
//!
//! `global-hotkey` makes a hidden window when its manager is created and
//! registers every key to it with `RegisterHotKey`, which binds the key to
//! the thread that owns the window: `WM_HOTKEY` is posted to that thread's
//! queue, and only a message loop on that thread passes it to the window
//! (whose procedure reports the press). A key registered from a thread with
//! no message loop does nothing, without an error. So this thread creates the
//! manager, runs the loop, and does every register and unregister; other
//! threads send it the call and wait for the answer. The window, and with it
//! every key, goes when the thread ends.
//!
//! Pulse's listener thread (`pulse-platform/src/hotkey.rs`) is the model: the
//! thread makes its message queue first, reports its id, and is woken for
//! queued calls with a thread message.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::thread::JoinHandle;

use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW, TranslateMessage, MSG,
    PM_NOREMOVE, WM_APP, WM_QUIT,
};

use super::{apply, lock, Backend, HotkeyError, Op, Place};

/// Posted to the thread when calls are waiting in its queue.
const WM_CALLS: u32 = WM_APP + 0x5C1;

type Call = (Op, Sender<Result<(), HotkeyError>>);
type MakeManager = Box<dyn FnOnce() -> Result<Box<dyn Backend>, String> + Send>;

pub(crate) struct OwnerThread {
    /// The thread's id, for its messages; `Err` when it could not start or
    /// could not make the manager (the reason).
    thread: Result<u32, String>,
    calls: Mutex<Sender<Call>>,
    join: Option<JoinHandle<()>>,
}

impl OwnerThread {
    /// Starts the thread, which makes the manager with `make`, and waits until
    /// it is ready for calls.
    pub(crate) fn spawn(make: MakeManager) -> Self {
        let (calls, queued) = mpsc::channel::<Call>();
        let (ready, started) = mpsc::channel();
        let join = std::thread::Builder::new()
            .name("scribe-hotkeys".into())
            .spawn(move || {
                // A panic would end the thread and with it every key, and
                // the callers would only see "stopped": leave a trace.
                let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run(make, queued, ready)
                }));
                if ran.is_err() {
                    log::error!("The hotkey thread panicked; global hotkeys stop working");
                }
            });
        let (thread, join) = match join {
            Ok(join) => {
                let thread = started
                    .recv()
                    .unwrap_or_else(|_| Err("the hotkey thread ended while starting".into()));
                (thread, Some(join))
            }
            Err(error) => (
                Err(format!("the hotkey thread could not start ({error})")),
                None,
            ),
        };
        if let Err(reason) = &thread {
            log::error!("Global hotkeys are unavailable: {reason}");
        }
        Self {
            thread,
            calls: Mutex::new(calls),
            join,
        }
    }
}

impl Place for OwnerThread {
    #[cfg(test)]
    fn thread_id(&self) -> Option<u32> {
        self.thread.as_ref().ok().copied()
    }

    /// The owner thread never waits for another call: that call waits for
    /// the owner thread (the service refuses instead).
    fn caller_may_wait(&self) -> bool {
        match self.thread {
            // SAFETY: only reads the calling thread's id.
            Ok(thread) => (unsafe { GetCurrentThreadId() }) != thread,
            Err(_) => true,
        }
    }

    fn run(&self, op: Op) -> Result<(), HotkeyError> {
        let thread = match &self.thread {
            Ok(thread) => *thread,
            Err(reason) => return Err(HotkeyError::Unavailable(reason.clone())),
        };
        // SAFETY: only reads the calling thread's id.
        if unsafe { GetCurrentThreadId() } == thread {
            // Nothing on this thread calls the service (the presses are
            // handed to the delivery thread), and waiting here for our own
            // loop would never end.
            return Err(HotkeyError::Unavailable(
                "a hotkey was registered from the hotkey thread itself".into(),
            ));
        }
        let (answer, answered) = mpsc::channel();
        lock(&self.calls)
            .send((op, answer))
            .map_err(|_| HotkeyError::Stopped)?;
        // SAFETY: a thread message with no pointers in it.
        if unsafe { PostThreadMessageW(thread, WM_CALLS, 0, 0) } == 0 {
            return Err(HotkeyError::Stopped);
        }
        answered.recv().unwrap_or(Err(HotkeyError::Stopped))
    }
}

impl Drop for OwnerThread {
    fn drop(&mut self) {
        if let Ok(thread) = self.thread {
            // SAFETY: a thread message with no pointers in it.
            unsafe { PostThreadMessageW(thread, WM_QUIT, 0, 0) };
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn run(make: MakeManager, queued: Receiver<Call>, ready: Sender<Result<u32, String>>) {
    // SAFETY: a zeroed MSG is valid; PeekMessageW makes this thread's message
    // queue, so a call posted from now on is kept until the loop reads it.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        PeekMessageW(&mut msg, std::ptr::null_mut(), WM_APP, WM_APP, PM_NOREMOVE);
    }
    // Made here, so its window (and every key) belongs to this thread.
    let manager = match make() {
        Ok(manager) => manager,
        Err(reason) => {
            let _ = ready.send(Err(reason));
            return;
        }
    };
    // SAFETY: only reads this thread's id.
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
    loop {
        // SAFETY: msg is a valid out pointer; a null window reads every
        // message of this thread, its windows' and its own.
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        let got = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
        if got == 0 {
            // WM_QUIT: the service stopped.
            break;
        }
        if got < 0 {
            log::error!(
                "The hotkey thread's message loop failed ({}); global hotkeys stop working",
                std::io::Error::last_os_error()
            );
            break;
        }
        if msg.hwnd.is_null() && msg.message == WM_CALLS {
            while let Ok((op, answer)) = queued.try_recv() {
                let _ = answer.send(apply(manager.as_ref(), op));
            }
            continue;
        }
        // WM_HOTKEY goes to the manager's window, whose procedure reports it.
        // SAFETY: msg came from GetMessageW on this thread.
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    // A call that raced the quit message gets an answer rather than a hang.
    while let Ok((_, answer)) = queued.try_recv() {
        let _ = answer.send(Err(HotkeyError::Stopped));
    }
    // The manager destroys its window here, on its own thread, which
    // releases every key it held.
    drop(manager);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkeys::tests::{
        check_many_threads, check_register_unregister_agree, check_taken_fails_alone, recorder,
        wait_for, FakeBackend, FakeSystem, REAL_SERVICE,
    };
    use crate::hotkeys::{GlobalHotKeyEvent, HotKey, HotKeyState, HotkeyService};
    use global_hotkey::hotkey::{Code, Modifiers};
    use std::sync::{Arc, PoisonError};
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, SendInput, UnregisterHotKey, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
        KEYEVENTF_KEYUP, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, VK_OEM_3,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, PostMessageW, WM_HOTKEY};

    /// Test-only keys nothing on a runner uses.
    const VK_F23: u32 = 0x86;
    const VK_F24: u32 = 0x87;

    fn test_key() -> HotKey {
        HotKey::new(
            Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT),
            Code::F24,
        )
    }

    fn other_key() -> HotKey {
        HotKey::new(
            Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT),
            Code::F23,
        )
    }

    const TEST_MODS: u32 = MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT;

    /// Whether some thread holds the key (Windows refuses a second
    /// registration with ERROR_HOTKEY_ALREADY_REGISTERED); a probe that
    /// succeeds is released at once.
    fn held_by_someone(vk: u32) -> bool {
        // SAFETY: registers to this thread (no window) and releases it.
        unsafe {
            if RegisterHotKey(std::ptr::null_mut(), 0xB0E3, TEST_MODS, vk) != 0 {
                UnregisterHotKey(std::ptr::null_mut(), 0xB0E3);
                false
            } else {
                true
            }
        }
    }

    fn fake_thread(system: &Arc<FakeSystem>) -> OwnerThread {
        let system = Arc::clone(system);
        OwnerThread::spawn(Box::new(move || {
            Ok(Box::new(FakeBackend(system)) as Box<dyn Backend>)
        }))
    }

    fn fake_service(system: &Arc<FakeSystem>) -> HotkeyService {
        let place = fake_thread(system);
        assert!(place.thread_id().is_some(), "the thread started");
        HotkeyService::with_place(Box::new(place), recorder().1)
    }

    /// Every call ran on one thread, the owner thread, not a caller's.
    fn all_calls_on_one_thread(system: &FakeSystem) {
        let calls = lock(&system.calls);
        assert!(!calls.is_empty());
        let threads: std::collections::HashSet<_> = calls.iter().map(|(_, id)| *id).collect();
        assert_eq!(
            threads.len(),
            1,
            "the calls ran on {} threads",
            threads.len()
        );
        assert!(!threads.contains(&std::thread::current().id()));
    }

    #[test]
    fn calls_run_on_the_owner_thread_and_agree() {
        let system = Arc::new(FakeSystem::default());
        let service = fake_service(&system);
        check_register_unregister_agree(&service, &system);
        all_calls_on_one_thread(&system);
    }

    #[test]
    fn a_taken_key_fails_alone_on_the_owner_thread() {
        let system = Arc::new(FakeSystem::default());
        let service = fake_service(&system);
        check_taken_fails_alone(&service, &system);
        all_calls_on_one_thread(&system);
    }

    #[test]
    fn calls_from_many_threads_reach_the_owner_thread() {
        let system = Arc::new(FakeSystem::default());
        let service = fake_service(&system);
        check_many_threads(&service, &system);
        all_calls_on_one_thread(&system);
    }

    #[test]
    fn a_manager_that_cannot_be_made_refuses_each_key() {
        let place = OwnerThread::spawn(Box::new(|| Err("no desktop".into())));
        assert_eq!(place.thread_id(), None);
        let service = HotkeyService::with_place(Box::new(place), recorder().1);
        assert_eq!(
            service.register(test_key()),
            Err(HotkeyError::Unavailable("no desktop".into()))
        );
    }

    /// The real service on the real system: the key is really held (another
    /// registration is refused) until it is released, a key another thread
    /// holds fails alone, and a press posted to the manager's window reaches
    /// the handler as a press and then a release, with the key.
    #[test]
    fn the_real_service_holds_keys_and_reports_presses() {
        let _real = REAL_SERVICE.lock().unwrap_or_else(PoisonError::into_inner);
        let presses = Arc::new(Mutex::new(Vec::<(HotKey, GlobalHotKeyEvent)>::new()));
        let sink = Arc::clone(&presses);
        let service = HotkeyService::start(
            move |hotkey, event| lock(&sink).push((hotkey, event)),
            |_| unreachable!("Windows does not use the main thread"),
        )
        .expect("the service starts");

        assert!(
            !held_by_someone(VK_F24),
            "the test key is free on this runner"
        );
        service
            .register(test_key())
            .expect("the test key registers");
        assert!(service.is_registered(test_key()));
        assert!(held_by_someone(VK_F24), "Windows does not see the key held");

        // Another thread takes F23 first: Scribe's registration fails alone.
        // SAFETY: registers to this thread (no window); released below.
        let taken = unsafe { RegisterHotKey(std::ptr::null_mut(), 0xB0E4, TEST_MODS, VK_F23) };
        assert_ne!(taken, 0, "the runner could not take F23 for the test");
        let error = service.register(other_key()).unwrap_err();
        // SAFETY: releases this thread's own registration.
        unsafe { UnregisterHotKey(std::ptr::null_mut(), 0xB0E4) };
        assert_eq!(error, HotkeyError::Taken(other_key()));
        assert_eq!(
            error.to_string(),
            "shift+control+alt+F23 is already in use by another app."
        );
        assert!(service.is_registered(test_key()));
        assert!(!service.is_registered(other_key()));

        // A press, as Windows posts it to the manager's window: the key's id,
        // and its virtual key in the high word (global-hotkey then polls that
        // key until it is up and reports the release).
        let window = owner_window(&service);
        // SAFETY: posts a plain message to a window of this process.
        let posted = unsafe {
            PostMessageW(
                window,
                WM_HOTKEY,
                test_key().id() as usize,
                ((VK_F24 << 16) | MOD_CONTROL | MOD_ALT | MOD_SHIFT) as LPARAM,
            )
        };
        assert_ne!(posted, 0);
        wait_for("a press and a release", || lock(&presses).len() == 2);
        let seen = lock(&presses).clone();
        assert_eq!(seen[0].0, test_key());
        assert_eq!(seen[0].1.state, HotKeyState::Pressed);
        assert_eq!(seen[1].0, test_key());
        assert_eq!(seen[1].1.state, HotKeyState::Released);

        service
            .unregister(test_key())
            .expect("the test key is released");
        assert!(!service.is_registered(test_key()));
        assert!(!held_by_someone(VK_F24), "Windows still sees the key held");

        // Stopping the service lets go of every key it still held.
        service.register(test_key()).unwrap();
        drop(service);
        assert!(
            !held_by_someone(VK_F24),
            "a stopped service still holds the key"
        );
    }

    /// The default toggle key, a lone backquote, whose id is 0: a real press
    /// of it reaches the handler, once. The engine's resting key watcher is
    /// woken by it (`scribe_core::hotkeys::handle_shortcut`). It presses a
    /// key, so it runs on a GitHub-hosted machine only.
    #[test]
    fn a_real_press_of_the_backquote_is_reported_once() {
        if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true") {
            return;
        }
        let _real = REAL_SERVICE.lock().unwrap_or_else(PoisonError::into_inner);
        let presses = Arc::new(Mutex::new(Vec::<(HotKey, GlobalHotKeyEvent)>::new()));
        let sink = Arc::clone(&presses);
        let service = HotkeyService::start(
            move |hotkey, event| lock(&sink).push((hotkey, event)),
            |_| unreachable!("Windows does not use the main thread"),
        )
        .expect("the service starts");
        let backquote = HotKey::new(None, Code::Backquote);
        assert_eq!(backquote.id(), 0);
        service.register(backquote).expect("the key registers");

        let send = |flags| {
            let input = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_OEM_3,
                        wScan: 0,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            // SAFETY: one initialized input, its size given.
            let sent = unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
            assert_eq!(sent, 1, "Windows took the key");
        };
        send(0);
        std::thread::sleep(std::time::Duration::from_millis(100));
        send(KEYEVENTF_KEYUP);

        wait_for("a press and a release", || lock(&presses).len() >= 2);
        std::thread::sleep(std::time::Duration::from_millis(200));
        let seen: Vec<_> = lock(&presses)
            .iter()
            .map(|(key, event)| (*key, event.state))
            .collect();
        assert_eq!(
            seen,
            [
                (backquote, HotKeyState::Pressed),
                (backquote, HotKeyState::Released)
            ]
        );
    }

    /// The manager's hidden window, found among the owner thread's windows.
    fn owner_window(service: &HotkeyService) -> HWND {
        unsafe extern "system" fn first(window: HWND, found: LPARAM) -> i32 {
            // SAFETY: `found` points at the HWND below, alive for the call.
            unsafe { *(found as *mut HWND) = window };
            0
        }
        let thread = service_thread(service);
        let mut window: HWND = std::ptr::null_mut();
        // SAFETY: the callback writes one HWND into `window`, which outlives
        // the call.
        unsafe { EnumThreadWindows(thread, Some(first), &mut window as *mut HWND as LPARAM) };
        assert!(!window.is_null(), "the hotkey thread has no window");
        window
    }

    fn service_thread(service: &HotkeyService) -> u32 {
        service
            .place
            .as_deref()
            .and_then(|place| place.thread_id())
            .expect("the hotkey thread runs")
    }
}
