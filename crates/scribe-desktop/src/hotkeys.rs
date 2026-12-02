//! The global hotkey service, replacing `tauri-plugin-global-shortcut` 2.4.1
//! (Phase 2 step 4, docs/NATIVE-PHASE2.md).
//!
//! The plugin was a thin layer over `global-hotkey` 0.8, and so is this. The
//! bindings and what a key press does stay in `scribe_core::hotkeys`; this
//! module only holds keys on the operating system and hands their presses
//! back.
//!
//! [`HotkeyService::start`] takes the press handler; `register`, `unregister`
//! and `is_registered` can then be called from any thread. Where the
//! `GlobalHotKeyManager` lives depends on the system, because each binds its
//! keys to a different thread:
//!
//! - Windows (`hotkeys/windows.rs`): `RegisterHotKey` binds a key to a window
//!   of the calling thread, and `WM_HOTKEY` arrives in that thread's message
//!   queue. So the service owns a thread with a message loop, creates the
//!   manager (and its hidden window) there, and sends every call to it and
//!   waits for the answer. The plugin used Tauri's main thread for the same
//!   reason (`lib.rs:96`-`:108`, its `run_main_thread!`).
//! - Linux (X11): `global-hotkey` already runs a thread of its own for the X
//!   connection, so the service calls the manager directly.
//! - macOS: the manager needs the main thread's run loop, so the shell gives
//!   [`HotkeyService::start`] a function that runs a task on its main thread
//!   (Tauri's `run_on_main_thread` today, `slint::invoke_from_event_loop` in
//!   Phase 3). A call made on the main thread itself runs at once, or is
//!   refused if another thread's call is in progress (it may be waiting for
//!   the main thread), rather than hanging both. The
//!   engine's rule stays: once the shell's event loop runs, it never
//!   registers from the main thread (`scribe_core::host::Host`).
//!
//! `global-hotkey` reports a press only by the key's id
//! ([`GlobalHotKeyEvent::id`]), through one handler per process
//! ([`GlobalHotKeyEvent::set_event_handler`], which can be set only once). The
//! service sets that handler the first time one starts, keeps the map from
//! ids to the [`HotKey`]s it holds, as the plugin did (`lib.rs:51`-`:68`,
//! `:107`-`:112`), and passes each press and release to the shell's handler
//! with its `HotKey`. Only one service runs at a time; a second
//! [`HotkeyService::start`] while one runs is refused, which is also why the
//! plugin (which sets the same handler) went in the same change as this.
//!
//! Presses reach the handler on a thread of the service's own, one at a time
//! and in the order the system sent them, never on the thread that owns the
//! manager: so the handler may register or release a key itself (the note
//! chord does), and a slow handler never holds up the Windows message loop.

use std::collections::HashMap;
use std::fmt;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

pub use global_hotkey::hotkey::HotKey;
pub use global_hotkey::{GlobalHotKeyEvent, HotKeyState};

#[cfg(any(target_os = "macos", test))]
mod main_thread;
#[cfg(windows)]
mod windows;

/// A task the shell runs on its main thread (macOS).
pub type MainThreadTask = Box<dyn FnOnce() + Send>;

/// Why a hotkey could not be held or released. Every message is a plain
/// sentence; the engine shows its own text in Settings
/// (`CommandError::hotkey_registration_failed`) and logs this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyError {
    /// Another program holds the key.
    Taken(HotKey),
    /// Scribe already holds the key.
    AlreadyHeld(HotKey),
    /// The system refused for another reason (the detail says which).
    Failed { hotkey: HotKey, detail: String },
    /// The system refused to release the key.
    ReleaseFailed { hotkey: HotKey, detail: String },
    /// Global hotkeys cannot be used in this session (the reason says why).
    Unavailable(String),
    /// The service stopped while the call waited.
    Stopped,
    /// A service is already running in this process.
    AlreadyRunning,
}

impl fmt::Display for HotkeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Taken(hotkey) => write!(f, "{hotkey} is already in use by another app."),
            Self::AlreadyHeld(hotkey) => write!(f, "Scribe already holds {hotkey}."),
            Self::Failed { hotkey, detail } => {
                write!(f, "{hotkey} could not be registered: {detail}.")
            }
            Self::ReleaseFailed { hotkey, detail } => {
                write!(f, "{hotkey} could not be released: {detail}.")
            }
            Self::Unavailable(reason) => write!(f, "Global hotkeys are unavailable: {reason}."),
            Self::Stopped => f.write_str("The hotkey service has stopped."),
            Self::AlreadyRunning => f.write_str("The hotkey service is already running."),
        }
    }
}

impl std::error::Error for HotkeyError {}

/// What the service asks of the place where the manager lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Register(HotKey),
    Unregister(HotKey),
}

/// The system side: `global-hotkey`'s manager, or a fake in the tests.
pub(crate) trait Backend {
    fn register(&self, hotkey: HotKey) -> global_hotkey::Result<()>;
    fn unregister(&self, hotkey: HotKey) -> global_hotkey::Result<()>;
}

impl Backend for global_hotkey::GlobalHotKeyManager {
    fn register(&self, hotkey: HotKey) -> global_hotkey::Result<()> {
        global_hotkey::GlobalHotKeyManager::register(self, hotkey)
    }

    fn unregister(&self, hotkey: HotKey) -> global_hotkey::Result<()> {
        global_hotkey::GlobalHotKeyManager::unregister(self, hotkey)
    }
}

/// Runs one call on a backend, with the error as a plain sentence.
pub(crate) fn apply(backend: &dyn Backend, op: Op) -> Result<(), HotkeyError> {
    match op {
        Op::Register(hotkey) => backend.register(hotkey).map_err(|error| match error {
            global_hotkey::Error::AlreadyRegistered(_) => HotkeyError::Taken(hotkey),
            other => HotkeyError::Failed {
                hotkey,
                detail: other.to_string(),
            },
        }),
        Op::Unregister(hotkey) => {
            backend
                .unregister(hotkey)
                .map_err(|error| HotkeyError::ReleaseFailed {
                    hotkey,
                    detail: error.to_string(),
                })
        }
    }
}

/// Where the manager lives, and how a call reaches it (see the module docs).
pub(crate) trait Place: Send + Sync {
    fn run(&self, op: Op) -> Result<(), HotkeyError>;

    /// Whether the calling thread may wait for another call to finish: false
    /// on the thread the manager lives on, which that call may be waiting for.
    fn caller_may_wait(&self) -> bool {
        true
    }

    /// The Windows thread that owns the manager, for the tests' messages.
    #[cfg(all(test, windows))]
    fn thread_id(&self) -> Option<u32> {
        None
    }
}

/// The manager called from the caller's thread (Linux, and the tests).
#[cfg(any(test, not(any(windows, target_os = "macos"))))]
pub(crate) struct Inline {
    backend: Result<Box<dyn Backend + Send + Sync>, String>,
}

#[cfg(any(test, not(any(windows, target_os = "macos"))))]
impl Inline {
    pub(crate) fn new(backend: Result<Box<dyn Backend + Send + Sync>, String>) -> Self {
        Self { backend }
    }
}

#[cfg(any(test, not(any(windows, target_os = "macos"))))]
impl Place for Inline {
    fn run(&self, op: Op) -> Result<(), HotkeyError> {
        match &self.backend {
            Ok(backend) => apply(backend.as_ref(), op),
            Err(reason) => Err(HotkeyError::Unavailable(reason.clone())),
        }
    }
}

/// The shell's handler for presses and releases.
type PressHandler = Box<dyn Fn(HotKey, GlobalHotKeyEvent) + Send>;

/// The keys the service holds, by `global-hotkey`'s id.
type Held = Arc<Mutex<HashMap<u32, HotKey>>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where `global-hotkey`'s process-wide handler sends events: the running
/// service's delivery thread, or nowhere.
static ROUTE: Mutex<Option<Sender<GlobalHotKeyEvent>>> = Mutex::new(None);
static HANDLER: std::sync::Once = std::sync::Once::new();

fn route(event: GlobalHotKeyEvent) {
    if let Some(events) = lock(&ROUTE).as_ref() {
        let _ = events.send(event);
    }
}

/// Holds global hotkeys for the shell and hands their presses to it. Stops
/// (and lets go of every key) when dropped.
pub struct HotkeyService {
    held: Held,
    /// Taken for the whole of a register or unregister, so the map and the
    /// system always agree; never taken by the delivery thread.
    ops: Mutex<()>,
    place: Option<Box<dyn Place>>,
    events: Option<Sender<GlobalHotKeyEvent>>,
    delivery: Option<JoinHandle<()>>,
    /// Whether `global-hotkey`'s handler routes to this service.
    live: bool,
}

impl HotkeyService {
    /// Starts the service. `on_press` gets every press and release of a key
    /// the service holds, with that key, on the service's delivery thread.
    ///
    /// `run_on_main_thread` runs a task on the shell's main thread and is
    /// used on macOS only (see the module docs); it must not wait for the
    /// task. Windows and Linux ignore it.
    ///
    /// When the system cannot give global hotkeys at all, the service still
    /// starts, logs why, and refuses each key with that reason, so Scribe
    /// runs and Settings says which hotkeys failed. The one error is a second
    /// service while one runs.
    pub fn start(
        on_press: impl Fn(HotKey, GlobalHotKeyEvent) + Send + 'static,
        run_on_main_thread: impl Fn(MainThreadTask) -> Result<(), String> + Send + Sync + 'static,
    ) -> Result<Self, HotkeyError> {
        let mut route_slot = lock(&ROUTE);
        if route_slot.is_some() {
            return Err(HotkeyError::AlreadyRunning);
        }
        // Before any manager exists: `global-hotkey` fixes its handler the
        // first time it sends an event (`get_or_init(|| None)`), so an event
        // sent before this would leave it unset for the life of the process.
        // An event that arrives before the route below is set finds no
        // service and is dropped; no key is held yet then.
        HANDLER.call_once(|| GlobalHotKeyEvent::set_event_handler(Some(route)));
        let place = system_place(run_on_main_thread);
        let mut service = Self::with_place(place, Box::new(on_press));
        *route_slot = service.events.clone();
        drop(route_slot);
        service.live = true;
        Ok(service)
    }

    /// The service over a given place, not connected to `global-hotkey`'s
    /// handler (the tests feed events through [`HotkeyService::deliver`]).
    pub(crate) fn with_place(place: Box<dyn Place>, on_press: PressHandler) -> Self {
        let held: Held = Arc::default();
        let (events, received) = mpsc::channel::<GlobalHotKeyEvent>();
        let delivery_held = Arc::clone(&held);
        let delivery = std::thread::Builder::new()
            .name("scribe-hotkey-events".into())
            .spawn(move || {
                for event in received {
                    // The plugin's dispatch: an id the service does not hold
                    // (a release after the key was let go) is dropped, and
                    // the map is not locked while the handler runs.
                    let hotkey = lock(&delivery_held).get(&event.id).copied();
                    if let Some(hotkey) = hotkey {
                        let delivered =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                on_press(hotkey, event)
                            }));
                        if delivered.is_err() {
                            log::error!("The handler for {hotkey} panicked");
                        }
                    }
                }
            })
            .map_err(|error| log::error!("Could not start the hotkey delivery thread: {error}"))
            .ok();
        Self {
            held,
            ops: Mutex::new(()),
            place: Some(place),
            events: Some(events),
            delivery,
            live: false,
        }
    }

    /// Holds `hotkey` for Scribe. Fails when another program or Scribe
    /// itself already holds it; the keys held before stay held either way.
    pub fn register(&self, hotkey: HotKey) -> Result<(), HotkeyError> {
        let _op = self.begin_op()?;
        if lock(&self.held).contains_key(&hotkey.id()) {
            return Err(HotkeyError::AlreadyHeld(hotkey));
        }
        self.place()?.run(Op::Register(hotkey))?;
        lock(&self.held).insert(hotkey.id(), hotkey);
        Ok(())
    }

    /// Lets go of `hotkey`. A key the service does not hold is already let
    /// go. When the system refuses, the key stays held, as with the plugin.
    pub fn unregister(&self, hotkey: HotKey) -> Result<(), HotkeyError> {
        let _op = self.begin_op()?;
        if !lock(&self.held).contains_key(&hotkey.id()) {
            return Ok(());
        }
        self.place()?.run(Op::Unregister(hotkey))?;
        lock(&self.held).remove(&hotkey.id());
        Ok(())
    }

    /// Whether the service holds `hotkey`.
    pub fn is_registered(&self, hotkey: HotKey) -> bool {
        lock(&self.held).contains_key(&hotkey.id())
    }

    fn place(&self) -> Result<&dyn Place, HotkeyError> {
        self.place.as_deref().ok_or(HotkeyError::Stopped)
    }

    /// Takes the lock that keeps one register or unregister at a time. On
    /// the thread the manager lives on (the main thread on macOS, the owner
    /// thread on Windows) the call must not wait for it: the thread holding
    /// it may itself be waiting for this thread, and both would hang. There
    /// the call is refused instead. The shell's setup registers on the main
    /// thread before anything else can, so it always gets the lock.
    fn begin_op(&self) -> Result<MutexGuard<'_, ()>, HotkeyError> {
        if self.place()?.caller_may_wait() {
            return Ok(lock(&self.ops));
        }
        match self.ops.try_lock() {
            Ok(guard) => Ok(guard),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => Ok(poisoned.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => Err(HotkeyError::Unavailable(
                "a hotkey was changed on the thread that owns the hotkeys while another thread was changing one".into(),
            )),
        }
    }

    /// Feeds an event as `global-hotkey` would.
    #[cfg(test)]
    pub(crate) fn deliver(&self, event: GlobalHotKeyEvent) {
        if let Some(events) = &self.events {
            let _ = events.send(event);
        }
    }
}

impl Drop for HotkeyService {
    fn drop(&mut self) {
        if self.live {
            *lock(&ROUTE) = None;
        }
        // The place first: on Windows this ends the thread that owns the
        // manager, whose window holds the keys, so they are free once the
        // drop returns.
        drop(self.place.take());
        drop(self.events.take());
        if let Some(delivery) = self.delivery.take() {
            if delivery.thread().id() != std::thread::current().id() {
                let _ = delivery.join();
            }
        }
    }
}

/// The real place for this system (see the module docs).
#[cfg(windows)]
fn system_place(
    _run_on_main_thread: impl Fn(MainThreadTask) -> Result<(), String> + Send + Sync + 'static,
) -> Box<dyn Place> {
    // OwnerThread::spawn logs why when the manager cannot be made.
    Box::new(windows::OwnerThread::spawn(Box::new(|| {
        global_hotkey::GlobalHotKeyManager::new()
            .map(|manager| Box::new(manager) as Box<dyn Backend>)
            .map_err(|error| error.to_string())
    })))
}

#[cfg(target_os = "macos")]
fn system_place(
    run_on_main_thread: impl Fn(MainThreadTask) -> Result<(), String> + Send + Sync + 'static,
) -> Box<dyn Place> {
    Box::new(main_thread::MainThread::new(
        Box::new(run_on_main_thread),
        main_thread::on_the_main_thread,
        Arc::new(|| {
            global_hotkey::GlobalHotKeyManager::new()
                .map(|manager| Box::new(manager) as Box<dyn Backend + Send>)
                .map_err(|error| log_unavailable(&error))
        }),
    ))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_place(
    _run_on_main_thread: impl Fn(MainThreadTask) -> Result<(), String> + Send + Sync + 'static,
) -> Box<dyn Place> {
    Box::new(Inline::new(
        global_hotkey::GlobalHotKeyManager::new()
            .map(|manager| Box::new(manager) as Box<dyn Backend + Send + Sync>)
            .map_err(|error| log_unavailable(&error)),
    ))
}

/// Logs that the manager could not be made, and returns the reason.
#[cfg(not(windows))]
fn log_unavailable(error: &global_hotkey::Error) -> String {
    log::error!("Global hotkeys are unavailable: {error}");
    error.to_string()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use global_hotkey::hotkey::{Code, Modifiers};
    use std::collections::HashSet;
    use std::time::Duration;

    /// A system that holds keys in a set; `taken` are held by another program.
    #[derive(Default)]
    pub(crate) struct FakeSystem {
        pub(crate) taken: Mutex<HashSet<HotKey>>,
        pub(crate) held: Mutex<HashSet<HotKey>>,
        pub(crate) calls: Mutex<Vec<(Op, std::thread::ThreadId)>>,
    }

    /// The fake as a backend, shared with the test that inspects it.
    pub(crate) struct FakeBackend(pub(crate) Arc<FakeSystem>);

    impl Backend for FakeBackend {
        fn register(&self, hotkey: HotKey) -> global_hotkey::Result<()> {
            let system = &self.0;
            lock(&system.calls).push((Op::Register(hotkey), std::thread::current().id()));
            if lock(&system.taken).contains(&hotkey) || !lock(&system.held).insert(hotkey) {
                return Err(global_hotkey::Error::AlreadyRegistered(hotkey));
            }
            Ok(())
        }

        fn unregister(&self, hotkey: HotKey) -> global_hotkey::Result<()> {
            let system = &self.0;
            lock(&system.calls).push((Op::Unregister(hotkey), std::thread::current().id()));
            if !lock(&system.held).remove(&hotkey) {
                return Err(global_hotkey::Error::FailedToUnRegister(hotkey));
            }
            Ok(())
        }
    }

    pub(crate) type Presses = Arc<Mutex<Vec<(HotKey, GlobalHotKeyEvent)>>>;

    pub(crate) fn recorder() -> (Presses, PressHandler) {
        let presses: Presses = Arc::default();
        let sink = Arc::clone(&presses);
        (
            presses,
            Box::new(move |hotkey, event| lock(&sink).push((hotkey, event))),
        )
    }

    pub(crate) fn wait_for(what: &str, done: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub(crate) fn toggle() -> HotKey {
        HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::F8)
    }

    pub(crate) fn paste() -> HotKey {
        HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::F9)
    }

    fn inline_service(system: &Arc<FakeSystem>) -> (HotkeyService, Presses) {
        let (presses, on_press) = recorder();
        let backend: Box<dyn Backend + Send + Sync> = Box::new(FakeBackend(Arc::clone(system)));
        let service = HotkeyService::with_place(Box::new(Inline::new(Ok(backend))), on_press);
        (service, presses)
    }

    /// Register, unregister and is-registered agree with each other and with
    /// the system.
    pub(crate) fn check_register_unregister_agree(service: &HotkeyService, system: &FakeSystem) {
        assert!(!service.is_registered(toggle()));
        assert_eq!(service.register(toggle()), Ok(()));
        assert!(service.is_registered(toggle()));
        assert!(!service.is_registered(paste()));
        assert!(lock(&system.held).contains(&toggle()));
        assert_eq!(service.unregister(toggle()), Ok(()));
        assert!(!service.is_registered(toggle()));
        assert!(lock(&system.held).is_empty());
        // Releasing a key that is not held asks nothing of the system.
        let calls = lock(&system.calls).len();
        assert_eq!(service.unregister(paste()), Ok(()));
        assert_eq!(lock(&system.calls).len(), calls);
    }

    /// A key another program holds fails alone, with a plain sentence; the
    /// other keys stay held. The engine side is `hotkeys.rs`'
    /// `a_taken_shortcut_fails_alone`.
    pub(crate) fn check_taken_fails_alone(service: &HotkeyService, system: &FakeSystem) {
        lock(&system.taken).insert(paste());
        assert_eq!(service.register(toggle()), Ok(()));
        let error = service.register(paste()).unwrap_err();
        assert_eq!(error, HotkeyError::Taken(paste()));
        assert_eq!(
            error.to_string(),
            "control+alt+F9 is already in use by another app."
        );
        assert!(service.is_registered(toggle()));
        assert!(!service.is_registered(paste()));
        // Scribe's own key a second time is refused without asking the system.
        let calls = lock(&system.calls).len();
        assert_eq!(
            service.register(toggle()),
            Err(HotkeyError::AlreadyHeld(toggle()))
        );
        assert_eq!(lock(&system.calls).len(), calls);
        assert!(service.is_registered(toggle()));
    }

    /// Many threads registering and releasing at once leave the service and
    /// the system agreeing.
    pub(crate) fn check_many_threads(service: &HotkeyService, system: &FakeSystem) {
        let codes = [Code::F1, Code::F2, Code::F3, Code::F4, Code::F5, Code::F6];
        std::thread::scope(|scope| {
            for (index, code) in codes.into_iter().enumerate() {
                scope.spawn(move || {
                    let hotkey = HotKey::new(Some(Modifiers::SHIFT), code);
                    for _ in 0..20 {
                        service.register(hotkey).unwrap();
                        assert!(service.is_registered(hotkey));
                        service.unregister(hotkey).unwrap();
                    }
                    // The even ones stay held.
                    if index % 2 == 0 {
                        service.register(hotkey).unwrap();
                    }
                });
            }
            // Everyone racing for the same key: exactly one wins.
            let wins = Arc::new(Mutex::new(0));
            for _ in 0..8 {
                let wins = Arc::clone(&wins);
                scope.spawn(move || {
                    if service.register(toggle()).is_ok() {
                        *lock(&wins) += 1;
                    }
                });
            }
        });
        for (index, code) in codes.into_iter().enumerate() {
            let hotkey = HotKey::new(Some(Modifiers::SHIFT), code);
            assert_eq!(service.is_registered(hotkey), index % 2 == 0);
            assert_eq!(lock(&system.held).contains(&hotkey), index % 2 == 0);
        }
        assert!(service.is_registered(toggle()));
        assert!(lock(&system.held).contains(&toggle()));
    }

    #[test]
    fn register_unregister_and_is_registered_agree() {
        let system = Arc::new(FakeSystem::default());
        let (service, _) = inline_service(&system);
        check_register_unregister_agree(&service, &system);
    }

    #[test]
    fn a_taken_key_fails_alone() {
        let system = Arc::new(FakeSystem::default());
        let (service, _) = inline_service(&system);
        check_taken_fails_alone(&service, &system);
    }

    #[test]
    fn calls_from_many_threads_at_once() {
        let system = Arc::new(FakeSystem::default());
        let (service, _) = inline_service(&system);
        check_many_threads(&service, &system);
    }

    #[test]
    fn press_and_release_reach_the_handler_with_their_key() {
        let system = Arc::new(FakeSystem::default());
        let (service, presses) = inline_service(&system);
        service.register(toggle()).unwrap();
        service.register(paste()).unwrap();
        let pressed = GlobalHotKeyEvent {
            id: paste().id(),
            state: HotKeyState::Pressed,
        };
        let released = GlobalHotKeyEvent {
            id: paste().id(),
            state: HotKeyState::Released,
        };
        service.deliver(pressed);
        service.deliver(released);
        wait_for("two events", || lock(&presses).len() == 2);
        assert_eq!(
            *lock(&presses),
            vec![(paste(), pressed), (paste(), released)]
        );
    }

    #[test]
    fn events_for_keys_not_held_are_dropped() {
        let system = Arc::new(FakeSystem::default());
        let (service, presses) = inline_service(&system);
        service.register(toggle()).unwrap();
        service.unregister(toggle()).unwrap();
        let late_release = GlobalHotKeyEvent {
            id: toggle().id(),
            state: HotKeyState::Released,
        };
        service.deliver(late_release);
        service.register(paste()).unwrap();
        let marker = GlobalHotKeyEvent {
            id: paste().id(),
            state: HotKeyState::Pressed,
        };
        service.deliver(marker);
        wait_for("the marker", || !lock(&presses).is_empty());
        assert_eq!(*lock(&presses), vec![(paste(), marker)]);
    }

    /// The handler may hold or release a key itself (the note chord does),
    /// and a panic in it does not stop later presses.
    #[test]
    fn the_handler_may_register_and_survives_a_panic() {
        let system = Arc::new(FakeSystem::default());
        let backend: Box<dyn Backend + Send + Sync> = Box::new(FakeBackend(Arc::clone(&system)));
        let service = Arc::new(Mutex::new(None::<Arc<HotkeyService>>));
        let reached = Arc::clone(&service);
        let handled = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&handled);
        let built = Arc::new(HotkeyService::with_place(
            Box::new(Inline::new(Ok(backend))),
            Box::new(move |hotkey, _event| {
                if hotkey == toggle() && lock(&log).is_empty() {
                    lock(&log).push("panic");
                    panic!("a handler bug");
                }
                let service = lock(&reached).clone().unwrap();
                let note = HotKey::new(None, Code::KeyQ);
                lock(&log).push(if service.register(note).is_ok() {
                    "registered"
                } else {
                    "refused"
                });
            }),
        ));
        *lock(&service) = Some(Arc::clone(&built));
        built.register(toggle()).unwrap();
        let press = GlobalHotKeyEvent {
            id: toggle().id(),
            state: HotKeyState::Pressed,
        };
        built.deliver(press);
        built.deliver(press);
        wait_for("both presses", || lock(&handled).len() == 2);
        assert_eq!(*lock(&handled), vec!["panic", "registered"]);
        assert!(built.is_registered(HotKey::new(None, Code::KeyQ)));
        // Break the cycle (the handler holds the service).
        lock(&service).take();
    }

    #[test]
    fn an_unavailable_system_refuses_each_key_with_the_reason() {
        let (_, on_press) = recorder();
        let service =
            HotkeyService::with_place(Box::new(Inline::new(Err("no display".into()))), on_press);
        let error = service.register(toggle()).unwrap_err();
        assert_eq!(error, HotkeyError::Unavailable("no display".into()));
        assert_eq!(
            error.to_string(),
            "Global hotkeys are unavailable: no display."
        );
        assert!(!service.is_registered(toggle()));
    }

    #[test]
    fn errors_read_as_plain_sentences() {
        let detail = "Unknown VKCode for F25".to_string();
        for (error, text) in [
            (
                HotkeyError::AlreadyHeld(toggle()),
                "Scribe already holds control+alt+F8.",
            ),
            (
                HotkeyError::Failed {
                    hotkey: toggle(),
                    detail: detail.clone(),
                },
                "control+alt+F8 could not be registered: Unknown VKCode for F25.",
            ),
            (
                HotkeyError::ReleaseFailed {
                    hotkey: toggle(),
                    detail,
                },
                "control+alt+F8 could not be released: Unknown VKCode for F25.",
            ),
            (HotkeyError::Stopped, "The hotkey service has stopped."),
            (
                HotkeyError::AlreadyRunning,
                "The hotkey service is already running.",
            ),
        ] {
            assert_eq!(error.to_string(), text);
            assert!(!text.contains("HotKey {"), "{text}");
        }
    }

    /// The real service, on this system's own place: one at a time, and a
    /// new one may start once the old one is dropped. On macOS the manager
    /// is made on the main thread only when a key is first registered, which
    /// a test thread cannot do, so this registers nothing there.
    #[test]
    fn only_one_real_service_runs_at_a_time() {
        let _real = REAL_SERVICE.lock().unwrap_or_else(PoisonError::into_inner);
        let first = HotkeyService::start(|_, _| {}, |_| Err("no main thread in a test".into()))
            .expect("the first service starts");
        assert!(matches!(
            HotkeyService::start(|_, _| {}, |_| Err("unused".into())),
            Err(HotkeyError::AlreadyRunning)
        ));
        drop(first);
        let again = HotkeyService::start(|_, _| {}, |_| Err("unused".into()));
        assert!(
            again.is_ok(),
            "a service starts again after the first stops"
        );
    }

    /// Tests that start the real service (one per process) take this lock.
    pub(crate) static REAL_SERVICE: Mutex<()> = Mutex::new(());
}
