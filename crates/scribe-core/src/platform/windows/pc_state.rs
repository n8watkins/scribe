//! Tells all-day listening what happens to the PC ([`Pc`]): the lock, another
//! user, sleep, the screen, the default microphone. Only while its engine is
//! open: nobody else is asked to be told anything.
//!
//! A window that is never shown gets the messages, on a thread of its own. It
//! is no message-only window, as those miss what Windows sends to all windows.
//! Sleep is *sent*: Windows waits until the window's procedure is back, for
//! about two seconds.

use std::{
    cell::OnceCell,
    ffi::c_void,
    mem::size_of,
    sync::{mpsc, Mutex, Once, PoisonError},
    thread::{self, JoinHandle},
    time::Duration,
};

use windows::{
    core::{implement, w, GUID, PCWSTR, PWSTR},
    Win32::{
        Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM},
        Media::Audio::{
            eCapture, eConsole, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
            IMMNotificationClient_Impl, MMDeviceEnumerator, DEVICE_STATE,
        },
        System::{
            Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED},
            LibraryLoader::GetModuleHandleW,
            Power::{
                RegisterPowerSettingNotification, RegisterSuspendResumeNotification,
                UnregisterPowerSettingNotification, UnregisterSuspendResumeNotification,
                HPOWERNOTIFY, POWERBROADCAST_SETTING,
            },
            RemoteDesktop::{
                WTSFreeMemory, WTSQuerySessionInformationW, WTSRegisterSessionNotification,
                WTSSessionInfoEx, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
                WTSINFOEXW, WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK,
                WTS_SESSIONSTATE_UNLOCK,
            },
            SystemInformation::GetTickCount,
        },
        UI::{
            Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
            Shell::PropertiesSystem::PROPERTYKEY,
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
                KillTimer, PostMessageW, RegisterClassW, SetTimer, DEVICE_NOTIFY_WINDOW_HANDLE,
                HMENU, MSG, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMECRITICAL, PBT_APMRESUMESUSPEND,
                PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE, WINDOW_EX_STYLE, WM_APP, WM_CLOSE,
                WM_POWERBROADCAST, WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSW, WS_POPUP,
                WTS_CONSOLE_CONNECT, WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT,
                WTS_REMOTE_DISCONNECT, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
            },
        },
    },
};

use scribe_ambient::CallApp;

use super::call_app::CallApps;
use crate::ambient::pc::{Pc, PcEvent, Tell};

const CLASS: PCWSTR = w!("ScribePcState");
/// Ends the thread. No other program sends it by accident, unlike WM_CLOSE.
const WM_END: u32 = WM_APP + 1;
/// Early after the start of Windows its session service may not answer yet.
const ASK_AGAIN: usize = 1;
const ASK_AGAIN_MS: u32 = 5_000;
/// GUID_SESSION_DISPLAY_STATUS of winnt.h: 0 off, 1 on, 2 dimmed. The screen
/// this user looks at, which over a remote connection is not the PC's own.
const SCREEN: GUID = GUID::from_u128(0x2b84c20e_ad23_4ddf_93db_05ffbd7efca5);

thread_local! {
    /// Of the thread the window belongs to.
    static TELL: OnceCell<Tell> = const { OnceCell::new() };
}

/// The PC this program runs on.
#[derive(Default)]
pub(crate) struct ThisPc {
    call_apps: Mutex<CallApps>,
}

impl Pc for ThisPc {
    fn is_locked(&self) -> bool {
        is_locked() == Some(true)
    }

    fn last_input(&self) -> Option<Duration> {
        last_input()
    }

    fn watch(&self, tell: Tell) -> Result<Box<dyn Send>, String> {
        Ok(Box::new(Watch::start(tell)?))
    }

    fn call_app(&self, app: &str) -> CallApp {
        let mut apps = self
            .call_apps
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        apps.call_app(app)
    }
}

/// The window and its thread, until this is dropped.
pub(crate) struct Watch {
    window: isize,
    thread: Option<JoinHandle<()>>,
}

impl Watch {
    pub(crate) fn start(tell: Tell) -> Result<Self, String> {
        let (ready, answer) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("ambient-windows".into())
            .spawn(move || run(tell, &ready))
            .map_err(|error| error.to_string())?;
        let window = answer
            .recv()
            .map_err(|_| "the thread for Windows' messages ended".to_string())?
            .map_err(|error| error.to_string())?;
        Ok(Self {
            window,
            thread: Some(thread),
        })
    }

    #[cfg(test)]
    pub(crate) fn window(&self) -> isize {
        self.window
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let window = HWND(self.window as *mut _);
        // SAFETY: a message with no pointers in it, to a window that is there
        // until this message ends it.
        let asked = unsafe { PostMessageW(window, WM_END, WPARAM(0), LPARAM(0)) };
        if let Err(error) = asked {
            log::error!("The window for Windows' messages can't be closed: {error}");
            return;
        }
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                log::error!("The thread for Windows' messages had panicked");
            }
        }
    }
}

fn run(tell: Tell, ready: &mpsc::Sender<windows::core::Result<isize>>) {
    TELL.with(|cell| {
        let _ = cell.set(tell.clone());
    });
    let window = match hidden_window() {
        Ok(window) => window,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let power = follow_power(window);
    follow_session(window, true);
    let microphone = FollowedMicrophone::start(tell);
    let _ = ready.send(Ok(window.0 as isize));

    let mut message = MSG::default();
    // SAFETY: a plain message loop on the window's own thread.
    while unsafe { GetMessageW(&mut message, HWND::default(), 0, 0) }.0 > 0 {
        if message.message == WM_END {
            break;
        }
        // SAFETY: as above.
        unsafe { DispatchMessageW(&message) };
    }

    drop(microphone);
    // SAFETY: what was registered for this window above, which is still there.
    // One that was not only makes its call fail.
    unsafe {
        let _ = WTSUnRegisterSessionNotification(window);
        let [sleep, screen] = power;
        if let Some(sleep) = sleep {
            let _ = UnregisterSuspendResumeNotification(sleep);
        }
        if let Some(screen) = screen {
            let _ = UnregisterPowerSettingNotification(screen);
        }
        let _ = DestroyWindow(window);
    }
}

fn hidden_window() -> windows::core::Result<HWND> {
    static CLASS_IS_THERE: Once = Once::new();
    // SAFETY: the class and its procedure live as long as the program, and no
    // pointer outlives a call.
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        CLASS_IS_THERE.call_once(|| {
            // Without it the window below can't be made, which says why.
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: CLASS,
                ..WNDCLASSW::default()
            });
        });
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            HWND::default(),
            HMENU::default(),
            instance,
            None,
        )
    }
}

fn tell(event: PcEvent) {
    // At the end of the thread it may be gone already.
    let tell = TELL
        .try_with(|cell| cell.get().cloned())
        .unwrap_or_default();
    if let Some(tell) = tell {
        tell(event);
    }
}

extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_POWERBROADCAST => {
            match wparam.0 as u32 {
                PBT_APMSUSPEND => tell(PcEvent::Sleeps),
                PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND | PBT_APMRESUMECRITICAL => {
                    // Its own message may come after this one.
                    if is_locked() == Some(true) {
                        tell(PcEvent::Locked);
                    }
                    tell(PcEvent::Woke);
                }
                PBT_POWERSETTINGCHANGE => {
                    // SAFETY: with this message Windows points at the setting
                    // until the procedure returns.
                    let setting = unsafe { (lparam.0 as *const POWERBROADCAST_SETTING).as_ref() };
                    match setting.map(|setting| (setting.PowerSetting, setting.Data[0])) {
                        Some((SCREEN, 0)) => tell(PcEvent::ScreenOff),
                        Some((SCREEN, 1)) => tell(PcEvent::ScreenOn),
                        _ => {}
                    }
                }
                _ => {}
            }
            LRESULT(1)
        }
        WM_WTSSESSION_CHANGE => {
            match wparam.0 as u32 {
                WTS_SESSION_LOCK => tell(PcEvent::Locked),
                WTS_SESSION_UNLOCK => tell(PcEvent::Unlocked),
                WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => tell(PcEvent::UserLeft),
                WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => tell(PcEvent::UserBack),
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == ASK_AGAIN => {
            follow_session(window, false);
            LRESULT(0)
        }
        // From a program that asks all of Scribe's windows to close. The
        // others answer; this one is needed as long as anything listens.
        WM_CLOSE => LRESULT(0),
        // SAFETY: what the procedure was called with.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// Sleep, also of a PC that never sleeps deeply (Modern Standby), whose
/// windows are only told when they ask; and the screen.
fn follow_power(window: HWND) -> [Option<HPOWERNOTIFY>; 2] {
    let window = HANDLE(window.0);
    // SAFETY: a window of this thread, and a GUID that lives as long as the
    // program.
    let asked = unsafe {
        [
            RegisterSuspendResumeNotification(window, DEVICE_NOTIFY_WINDOW_HANDLE),
            RegisterPowerSettingNotification(window, &SCREEN, DEVICE_NOTIFY_WINDOW_HANDLE),
        ]
    };
    asked.map(|answer| {
        answer
            .inspect_err(|error| log::error!("Windows won't tell of sleep or the screen: {error}"))
            .ok()
    })
}

/// The lock and other users. Until Windows agrees to tell of them it is asked
/// every few seconds, and for the lock itself too.
fn follow_session(window: HWND, first: bool) {
    // SAFETY: a window of this thread; the timer sends it a message.
    let followed = unsafe { WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) };
    match followed {
        Ok(()) if first => {}
        Ok(()) => {
            log::info!("Windows tells of the lock now");
            // SAFETY: as above.
            let _ = unsafe { KillTimer(window, ASK_AGAIN) };
        }
        Err(error) if first => {
            log::warn!("Windows does not tell of the lock yet: {error}");
            // SAFETY: as above.
            if unsafe { SetTimer(window, ASK_AGAIN, ASK_AGAIN_MS, None) } == 0 {
                log::error!("And it can't be asked again");
            }
        }
        Err(_) => {}
    }
    match is_locked() {
        Some(true) => tell(PcEvent::Locked),
        Some(false) => tell(PcEvent::Unlocked),
        None => {}
    }
}

/// How long ago this user last pressed a key or moved the mouse, a pen or a
/// finger, also over a remote connection. Windows keeps that anyway: asking
/// costs next to nothing and reads no key. What a program types or clicks
/// counts too. A video that plays does not, and a game controller is not
/// promised to.
fn last_input() -> Option<Duration> {
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: Windows fills in the structure, which says how large it is.
    let now = unsafe {
        if !GetLastInputInfo(&mut last).as_bool() {
            return None;
        }
        GetTickCount()
    };
    Some(ticks_between(last.dwTime, now))
}

/// Windows counts the milliseconds since it started in 32 bits, which begin
/// again after 49.7 days. A program that sends input may date it a little
/// ahead: that is now, and not 49.7 days ago.
fn ticks_between(input: u32, now: u32) -> Duration {
    const AHEAD: u32 = 60_000;
    let ago = now.wrapping_sub(input);
    let ago = if ago > u32::MAX - AHEAD { 0 } else { ago };
    Duration::from_millis(ago.into())
}

/// `None` when Windows can't say.
fn is_locked() -> Option<bool> {
    let mut answer = PWSTR::null();
    let mut size = 0u32;
    // SAFETY: Windows fills in a buffer of its own and its size. The buffer is
    // read only when it is as large as the structure, and then given back.
    let flags = unsafe {
        WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut answer,
            &mut size,
        )
        .ok()?;
        let flags = (!answer.is_null() && size as usize >= size_of::<WTSINFOEXW>())
            .then(|| answer.0.cast::<WTSINFOEXW>().read_unaligned())
            .filter(|info| info.Level == 1)
            .map(|info| info.Data.WTSInfoExLevel1.SessionFlags as u32);
        WTSFreeMemory(answer.0.cast::<c_void>());
        flags?
    };
    match flags {
        WTS_SESSIONSTATE_LOCK => Some(true),
        WTS_SESSIONSTATE_UNLOCK => Some(false),
        _ => None,
    }
}

/// Windows' default microphone, until this is dropped.
struct FollowedMicrophone {
    /// The devices and what they call.
    asked: Option<(IMMDeviceEnumerator, IMMNotificationClient)>,
}

impl FollowedMicrophone {
    fn start(tell: Tell) -> Self {
        let asked = || -> windows::core::Result<_> {
            // SAFETY: COM first, and never given back: the last one to do that
            // would unload it under the microphones that are open. Both live
            // until `drop` takes the callback back.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let devices: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                let callback: IMMNotificationClient = DefaultMicrophone(tell).into();
                devices.RegisterEndpointNotificationCallback(&callback)?;
                Ok((devices, callback))
            }
        };
        let asked = asked()
            .inspect_err(|error| log::warn!("Windows won't tell of a new microphone: {error}"))
            .ok();
        Self { asked }
    }
}

impl Drop for FollowedMicrophone {
    fn drop(&mut self) {
        if let Some((devices, callback)) = self.asked.take() {
            // SAFETY: registered in `start`.
            let _ = unsafe { devices.UnregisterEndpointNotificationCallback(&callback) };
        }
    }
}

/// Windows calls it on a thread of its own, which may not be held up: `tell`
/// only passes this on.
#[implement(IMMNotificationClient)]
struct DefaultMicrophone(Tell);

#[allow(non_snake_case)]
impl IMMNotificationClient_Impl for DefaultMicrophone_Impl {
    /// The microphone dictation and listening open is the one for `eConsole`;
    /// Windows tells of the other roles too.
    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        if (flow, role) == (eCapture, eConsole) {
            (self.0)(PcEvent::NewDefaultMicrophone);
        }
        Ok(())
    }

    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> windows::core::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{Arc, Mutex},
        time::Instant,
    };
    use windows::Win32::{
        Media::Audio::{eCommunications, eRender},
        System::SystemInformation::GetTickCount64,
        UI::WindowsAndMessaging::{IsWindow, IsWindowVisible, SendMessageW},
    };

    /// The real window, told what Windows tells it. What the PC says about
    /// itself at the start (its lock, its screen) is not looked at.
    #[test]
    fn windows_messages_are_told_until_nobody_wants_them() {
        let told: Arc<Mutex<Vec<PcEvent>>> = Arc::default();
        let tell: Tell = {
            let told = Arc::clone(&told);
            Arc::new(move |event| told.lock().unwrap().push(event))
        };
        let watch = Watch::start(Arc::clone(&tell)).unwrap();
        let window = HWND(watch.window() as *mut _);
        // Asked to tell of the screen, Windows tells at once how it is now. That
        // comes first here, or it would come between two of the messages below.
        // (A dimmed screen is told of too, but not passed on.)
        let from = Instant::now();
        let is_screen = |event: &PcEvent| matches!(event, PcEvent::ScreenOn | PcEvent::ScreenOff);
        while !told.lock().unwrap().iter().any(is_screen) && from.elapsed() < Duration::from_secs(5)
        {
            thread::sleep(Duration::from_millis(5));
        }
        let send = |message, what: u32, about: isize| {
            told.lock().unwrap().clear();
            // SAFETY: the window is there, and `about` points at a setting
            // that outlives the call, or at nothing.
            let answer =
                unsafe { SendMessageW(window, message, WPARAM(what as usize), LPARAM(about)) };
            // Sent and not posted: it was told before this returned.
            (answer.0, told.lock().unwrap().clone())
        };
        let session = |what| send(WM_WTSSESSION_CHANGE, what, 0).1;
        assert_eq!(session(WTS_SESSION_LOCK), [PcEvent::Locked]);
        assert_eq!(session(WTS_SESSION_UNLOCK), [PcEvent::Unlocked]);
        for (left, back) in [
            (WTS_CONSOLE_DISCONNECT, WTS_CONSOLE_CONNECT),
            (WTS_REMOTE_DISCONNECT, WTS_REMOTE_CONNECT),
        ] {
            assert_eq!(session(left), [PcEvent::UserLeft]);
            assert_eq!(session(back), [PcEvent::UserBack]);
        }

        let slept = send(WM_POWERBROADCAST, PBT_APMSUSPEND, 0);
        assert_eq!(slept, (1, vec![PcEvent::Sleeps]));
        for woke in [PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND] {
            let (_, told) = send(WM_POWERBROADCAST, woke, 0);
            assert_eq!(told.last(), Some(&PcEvent::Woke));
            assert_eq!(told.contains(&PcEvent::Locked), told.len() == 2);
        }
        let screen = |guid, state| {
            let setting = POWERBROADCAST_SETTING {
                PowerSetting: guid,
                DataLength: 4,
                Data: [state],
            };
            let about = &raw const setting as isize;
            send(WM_POWERBROADCAST, PBT_POWERSETTINGCHANGE, about).1
        };
        assert_eq!(screen(SCREEN, 0), [PcEvent::ScreenOff]);
        assert_eq!(screen(SCREEN, 1), [PcEvent::ScreenOn]);
        assert_eq!(screen(SCREEN, 2), [], "dimmed");
        assert_eq!(screen(GUID::zeroed(), 0), []);

        // Nobody sees it, and nobody but Scribe closes it.
        send(WM_CLOSE, 0, 0);
        // SAFETY: plain questions about a window.
        unsafe {
            assert!(IsWindow(window).as_bool());
            assert!(!IsWindowVisible(window).as_bool());
        }
        drop(watch);
        // SAFETY: as above.
        assert!(!unsafe { IsWindow(window) }.as_bool());
        assert_eq!(Arc::strong_count(&tell), 1, "all of it let go");
    }

    /// Real Windows. Nothing is typed for it: somebody may be at this PC, so
    /// a newer input is fine, and one older than Windows itself is not.
    #[test]
    fn windows_knows_when_the_pc_was_last_used() {
        // SAFETY: a plain question.
        let runs_for = || Duration::from_millis(unsafe { GetTickCount64() });
        let first = last_input().expect("Windows can say");
        assert!(first <= runs_for(), "{first:?}");
        let from = Instant::now();
        thread::sleep(Duration::from_millis(300));
        let second = ThisPc::default().last_input().expect("Windows can say");
        // Both of Windows' clocks tick every 16 ms at the slowest.
        let most = first + from.elapsed() + Duration::from_millis(50);
        assert!(second <= most, "{first:?}, then {second:?}");
        let untouched = second + Duration::from_millis(50) >= first + Duration::from_millis(300);
        assert!(untouched || second <= from.elapsed(), "{second:?}");
    }

    #[test]
    fn the_time_since_the_last_input_goes_on_when_windows_counts_from_zero_again() {
        assert_eq!(ticks_between(1_000, 3_500), Duration::from_millis(2_500));
        assert_eq!(
            ticks_between(u32::MAX - 999, 500),
            Duration::from_millis(1_500)
        );
        assert_eq!(ticks_between(7, 7), Duration::ZERO);
        assert_eq!(ticks_between(3_020, 3_000), Duration::ZERO);
        assert_eq!(ticks_between(20, u32::MAX), Duration::ZERO);
    }

    #[test]
    fn only_the_microphone_in_use_counts() {
        let told: Arc<Mutex<Vec<PcEvent>>> = Arc::default();
        let callback: IMMNotificationClient = {
            let told = Arc::clone(&told);
            DefaultMicrophone(Arc::new(move |event| told.lock().unwrap().push(event))).into()
        };
        let changed = |flow, role| {
            // SAFETY: no device is a valid answer: there is none left.
            unsafe { callback.OnDefaultDeviceChanged(flow, role, PCWSTR::null()) }.unwrap();
            std::mem::take(&mut *told.lock().unwrap())
        };
        assert_eq!(changed(eRender, eConsole), []);
        assert_eq!(changed(eCapture, eCommunications), []);
        assert_eq!(changed(eCapture, eConsole), [PcEvent::NewDefaultMicrophone]);
    }
}
