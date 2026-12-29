//! Q and A on a real keyboard, in front of a real window: while something
//! records a tap switches what it becomes and does not reach the window, and
//! any other time the letters are the window's.
//!
//! It also tells which of the two Windows gives with hold-to-talk's default
//! Ctrl+Win. Windows keeps Ctrl+Win+Q for Quick Assist, so a refusal there is
//! only told of; a refusal of a letter by itself is a failure. Ctrl+Win with a
//! letter that was refused is never pressed: it would do what Windows has it
//! for.
//!
//! It presses keys and takes the foreground, so it runs on a GitHub-hosted
//! machine only. The keys go in as scan codes, as a keyboard's do, and the
//! engine registers and releases its keys with Windows itself. Only the
//! recordings are made up.

use std::io::Write;
use std::mem::size_of;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, Mutex, PoisonError,
};
use std::thread;
use std::time::{Duration, Instant};

use global_hotkey::{
    hotkey::{HotKey, Modifiers},
    GlobalHotKeyEvent, GlobalHotKeyManager,
};
use windows::core::w;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, MOUSE_EVENT_FLAGS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetMessageW, PostMessageW, PostQuitMessage, PostThreadMessageW, RegisterClassExW, SetCursorPos,
    SetForegroundWindow, SetWindowPos, TranslateMessage, HWND_TOPMOST, MSG, SWP_SHOWWINDOW,
    WINDOW_EX_STYLE, WM_APP, WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_QUIT, WNDCLASSEXW,
    WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

use crate::{
    app_state::AppEvent,
    core::{test_core::TestCore, Core},
    dictation_worker::Intent,
    events::CoreEvent,
    hotkeys,
    key_watch::KEYS_IN_A_TEST,
    letter_keys::{Letter, Works},
    send_voice::{self, VoiceSendEvent},
    settings::{HotkeySettings, TriggerEdge},
};

/// A key of the keyboard: where it sits, and what Windows calls it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Key {
    scan: u16,
    extended: bool,
    virtual_key: u16,
}

const fn plain(scan: u16, virtual_key: u16) -> Key {
    Key {
        scan,
        extended: false,
        virtual_key,
    }
}

const Q: Key = plain(0x10, 0x51);
const A: Key = plain(0x1E, 0x41);
const CTRL: Key = plain(0x1D, 0x11);
const SHIFT: Key = plain(0x2A, 0x10);
const BACKQUOTE: Key = plain(0x29, 0xC0);
const WIN: Key = Key {
    scan: 0x5B,
    extended: true,
    virtual_key: 0x5B,
};
const EVERY_KEY: [Key; 6] = [Q, A, CTRL, SHIFT, BACKQUOTE, WIN];

fn key_of(letter: Letter) -> Key {
    match letter {
        Letter::Note => Q,
        Letter::Voice => A,
    }
}

/// What hold-to-talk holds down.
fn hold_modifiers() -> Modifiers {
    Modifiers::CONTROL | Modifiers::SUPER
}

/// Says it past the test harness, which hides what a passing test prints.
fn say(line: &str) {
    let _ = writeln!(std::io::stderr(), "letter keys: {line}");
}

fn send(input: INPUT) {
    // SAFETY: one initialized input, its size given.
    let sent = unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
    assert_eq!(sent, 1, "Windows took the input");
}

fn press(key: Key, mut flags: KEYBD_EVENT_FLAGS) {
    flags |= KEYEVENTF_SCANCODE;
    if key.extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    send(INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wScan: key.scan,
                dwFlags: flags,
                ..Default::default()
            },
        },
    });
}

fn down(key: Key) {
    press(key, KEYBD_EVENT_FLAGS::default());
}

fn up(key: Key) {
    press(key, KEYEVENTF_KEYUP);
}

/// A tap as a person makes it.
fn tap(key: Key) {
    down(key);
    millis(50);
    up(key);
    millis(50);
}

fn tap_with(modifier: Key, key: Key) {
    down(modifier);
    millis(50);
    tap(key);
    up(modifier);
    millis(50);
}

fn mouse(flags: MOUSE_EVENT_FLAGS) {
    send(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                ..Default::default()
            },
        },
    });
}

fn millis(time: u64) {
    thread::sleep(Duration::from_millis(time));
}

/// Whether `right` comes true within `time`.
fn comes_true(time: Duration, right: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while !right() {
        if start.elapsed() > time {
            return false;
        }
        millis(1);
    }
    true
}

fn wait_for(what: &str, right: impl Fn() -> bool) {
    assert!(
        comes_true(Duration::from_secs(10), right),
        "{what}: not yet"
    );
}

fn is_down(key: Key) -> bool {
    // SAFETY: takes a key's number.
    unsafe { GetAsyncKeyState(i32::from(key.virtual_key)) as u16 & 0x8000 != 0 }
}

/// Lets every key go when the test ends, however it does.
struct KeysUp;

impl Drop for KeysUp {
    fn drop(&mut self) {
        for key in EVERY_KEY {
            if is_down(key) {
                up(key);
            }
        }
    }
}

// The app in front: a window that writes down which keys reach it.

static ARRIVED: Mutex<Vec<u16>> = Mutex::new(Vec::new());

/// The letters and backquotes that reached the window since the last call.
fn arrived() -> Vec<u16> {
    let mut keys = ARRIVED.lock().unwrap_or_else(PoisonError::into_inner);
    let mut keys = std::mem::take(&mut *keys);
    keys.retain(|key| [Q, A, BACKQUOTE].iter().any(|one| one.virtual_key == *key));
    keys
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_KEYDOWN => {
            let mut keys = ARRIVED.lock().unwrap_or_else(PoisonError::into_inner);
            keys.push(wparam.0 as u16);
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        WM_CLOSE => {
            let _ = DestroyWindow(window);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(window, message, wparam, lparam)
}

/// Runs this thread's messages until it is told to quit.
fn run_messages(mut each: impl FnMut()) {
    let mut message = MSG::default();
    // SAFETY: the usual message loop of this thread.
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
            each();
        }
    }
}

/// Shows the window, tells its handle, and runs it until it is closed.
fn run_window(ready: &mpsc::Sender<isize>) {
    // SAFETY: a window class and a window of this thread, made as Windows
    // documents it; every string is a literal.
    let window = unsafe {
        let module: HINSTANCE = GetModuleHandleW(None).expect("this module").into();
        let class = w!("ScribeLetterKeysProof");
        let registered = RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(procedure),
            hInstance: module,
            lpszClassName: class,
            ..Default::default()
        });
        assert_ne!(registered, 0, "the window class");
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("Scribe letter keys proof"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            60,
            60,
            640,
            420,
            None,
            None,
            module,
            None,
        )
        .expect("the window")
    };
    let _ = ready.send(window.0 as isize);
    run_messages(|| {});
}

#[derive(Clone, Copy)]
struct Window(isize);

impl Window {
    fn handle(self) -> HWND {
        HWND(self.0 as *mut _)
    }

    fn is_in_front(self) -> bool {
        // SAFETY: only asks.
        unsafe { GetForegroundWindow() == self.handle() }
    }

    /// Clicks into it, as a person does, and sees that a key arrives there.
    fn bring_to_front(self) {
        // SAFETY: a window handle and plain values.
        unsafe {
            let _ = SetWindowPos(
                self.handle(),
                HWND_TOPMOST,
                60,
                60,
                640,
                420,
                SWP_SHOWWINDOW,
            );
            let _ = SetForegroundWindow(self.handle());
            millis(200);
            let _ = SetCursorPos(380, 270);
        }
        mouse(MOUSEEVENTF_LEFTDOWN);
        mouse(MOUSEEVENTF_LEFTUP);
        wait_for("the window in front", || self.is_in_front());
        millis(200);
        arrived();
    }
}

// Windows' hotkeys, taken and released as the engine asks.

/// A shortcut to register (true) or to release, and where the answer goes.
type Request = (HotKey, bool, mpsc::Sender<Result<(), String>>);

/// Registers with Windows what is asked for. Windows tells the thread that
/// registered a hotkey of its presses, so all of them are this one's.
fn run_hotkeys(ready: &mpsc::Sender<u32>, requests: &mpsc::Receiver<Request>) {
    let manager = GlobalHotKeyManager::new().expect("a hotkey manager");
    // SAFETY: asks for this thread's number.
    let _ = ready.send(unsafe { GetCurrentThreadId() });
    run_messages(|| {
        while let Ok((key, take, answer)) = requests.try_recv() {
            let start = Instant::now();
            let done = if take {
                manager.register(key)
            } else {
                manager.unregister(key)
            };
            let done = done.map_err(|error| error.to_string());
            say(&format!(
                "{} {key}: {done:?}, Windows took {:?}",
                if take { "register" } else { "release" },
                start.elapsed()
            ));
            let _ = answer.send(done);
        }
    });
}

// Scribe.

/// What went wrong, told of together at the end.
#[derive(Default)]
struct Failures(Vec<String>);

impl Failures {
    fn check(&mut self, right: bool, what: &str) {
        if !right {
            say(&format!("WRONG: {what}"));
            self.0.push(what.to_string());
        }
    }
}

const TEXT: &str = "text";
const NOTE: &str = "note";
const AUDIO: &str = "audio";

fn as_what(letter: Letter) -> &'static str {
    match letter {
        Letter::Note => NOTE,
        Letter::Voice => AUDIO,
    }
}

/// A made-up recording. It ends when this is dropped, so that the thread that
/// watches it does too, whatever a check does.
struct Recording<'a> {
    test: &'a TestCore,
    session: &'a str,
    /// The events sent before it began.
    before: usize,
}

impl<'a> Recording<'a> {
    fn begin(test: &'a TestCore, session: &'a str, is_note: bool) -> Self {
        let before = test.host.events().len();
        test.core
            .backend()
            .transition_app_state(AppEvent::StartRecording)
            .expect("records");
        let recording = Self {
            test,
            session,
            before,
        };
        send_voice::began(&test.core, session, is_note);
        recording
    }

    /// What it would become now.
    fn state(&self) -> &'static str {
        let choices = self.test.core.backend().send_voice();
        if choices.is_note(self.session) == Some(true) {
            return NOTE;
        }
        let events = self.test.host.events();
        let voice = events[self.before..].iter().rev().find_map(|event| {
            if let CoreEvent::VoiceSend(VoiceSendEvent::Recording { voice }) = event {
                Some(*voice)
            } else {
                None
            }
        });
        if voice == Some(true) {
            AUDIO
        } else {
            TEXT
        }
    }

    fn becomes(&self, what: &str) -> bool {
        comes_true(Duration::from_secs(2), || self.state() == what)
    }

    /// Which letters switch it, once they are taken.
    fn letters(&self) -> Works {
        let found = || {
            let events = self.test.host.events();
            events[self.before..].iter().find_map(|event| match event {
                CoreEvent::LetterKeys(works) => Some(*works),
                _ => None,
            })
        };
        wait_for("the letters", || found().is_some());
        found().expect("just seen")
    }
}

impl Drop for Recording<'_> {
    fn drop(&mut self) {
        send_voice::asked(&self.test.core, Intent::Cancel);
        let backend = self.test.core.backend();
        let _ = backend.transition_app_state(AppEvent::CancelRecording);
    }
}

/// Runs `body` on a recording whose keys are watched.
fn record(test: &TestCore, session: &str, is_note: bool, body: impl FnOnce(&Recording)) {
    thread::scope(|scope| {
        let recording = Recording::begin(test, session, is_note);
        scope.spawn(|| send_voice::watch(&test.core, session));
        body(&recording);
    });
}

fn ran(test: &TestCore) -> Vec<String> {
    test.ran.lock().unwrap().clone()
}

/// Forgets what ran, does `keys`, and says what ran then.
fn runs(test: &TestCore, keys: impl FnOnce()) -> Vec<String> {
    test.ran.lock().unwrap().clear();
    keys();
    comes_true(Duration::from_secs(2), || !ran(test).is_empty());
    // A second one would be a mistake.
    millis(200);
    ran(test)
}

/// The letters by themselves while a recording runs, and after it.
fn plain_taps(test: &TestCore, failures: &mut Failures) {
    for is_note in [false, true] {
        let from = if is_note { NOTE } else { TEXT };
        let session = format!("taps on a {from}");
        let start = Instant::now();
        record(test, &session, is_note, |recording| {
            let works = recording.letters();
            say(&format!(
                "{session}: {works:?} {:?} after the start",
                start.elapsed()
            ));
            failures.check(
                works.note && works.voice,
                &format!("{session}: Windows gave {works:?}"),
            );
            failures.check(recording.state() == from, &format!("{session}: its start"));
            let mut now = from;
            for letter in [
                Letter::Note,
                Letter::Voice,
                Letter::Note,
                Letter::Note,
                Letter::Voice,
                Letter::Voice,
                Letter::Voice,
                Letter::Note,
                // Text at the end, where a tap of Shift would show below.
                Letter::Note,
            ] {
                let was = now;
                now = if as_what(letter) == was {
                    TEXT
                } else {
                    as_what(letter)
                };
                tap(key_of(letter));
                let line = format!("{session}: {letter:?} tapped, {was} to {now}");
                failures.check(recording.becomes(now), &line);
            }
            let keys = arrived();
            failures.check(
                keys.is_empty(),
                &format!("{session}: {keys:x?} reached the app"),
            );

            for modifier in [SHIFT, CTRL] {
                for key in [Q, A] {
                    let line = format!("{session}: {key:?} with {modifier:?}");
                    tap_with(modifier, key);
                    millis(100);
                    let keys = arrived();
                    failures.check(
                        keys == [key.virtual_key],
                        &format!("{line}: {keys:x?} reached the app"),
                    );
                    failures.check(recording.state() == now, &format!("{line} switched it"));
                }
            }
        });
        for key in [Q, A] {
            tap(key);
        }
        millis(100);
        let keys = arrived();
        failures.check(
            keys == [Q.virtual_key, A.virtual_key],
            &format!("{session}, over: {keys:x?} reached the app"),
        );
    }
}

/// The toggle key held, and a letter tapped with it: a start or a stop as that.
fn toggle_key_holds(test: &TestCore, failures: &mut Failures) {
    let hold = |letter: Letter| {
        down(BACKQUOTE);
        millis(100);
        tap(key_of(letter));
        up(BACKQUOTE);
    };
    for (letter, starts) in [
        (Letter::Note, "StartNote"),
        (
            Letter::Voice,
            "Start { request: None, allow_auto_stop: true }",
        ),
    ] {
        let what = as_what(letter);
        let session = format!("held as {what}");
        let started = runs(test, || hold(letter));
        failures.check(started == [starts], &format!("{session} ran {started:?}"));
        for first in [None, Some(Letter::Note), Some(Letter::Voice)] {
            // The start that was asked for, then one from the toggle key alone.
            let is_note = letter == Letter::Note && first.is_none();
            let session = format!("{session}, {first:?} before the stop");
            record(test, &session, is_note, |recording| {
                recording.letters();
                if let Some(first) = first {
                    tap(key_of(first));
                    let line = format!("{session}: before the stop");
                    failures.check(recording.becomes(as_what(first)), &line);
                } else {
                    let line = format!("{session}: its start");
                    failures.check(recording.becomes(what), &line);
                }
                let stopped = runs(test, || hold(letter));
                failures.check(stopped == ["Stop"], &format!("{session} ran {stopped:?}"));
                let end = recording.state();
                failures.check(end == what, &format!("{session}: it ended as {end}"));
            });
        }
        let keys = arrived();
        failures.check(
            keys.is_empty(),
            &format!("{session}: {keys:x?} reached the app"),
        );
    }
}

/// Which letters Windows gives with hold-to-talk's keys.
fn given_with_the_hold(test: &TestCore) -> Vec<Letter> {
    use crate::host::Host as _;
    let mut given = Letter::ALL.to_vec();
    given.retain(|letter| {
        let key = letter.key(hold_modifiers());
        let answer = test.host.register_shortcut(key);
        if answer.is_ok() {
            test.host.unregister_shortcut(key).expect("released");
        }
        say(&format!("RESULT Ctrl+Win with {letter:?}: {answer:?}"));
        answer.is_ok()
    });
    given
}

/// Hold-to-talk on Ctrl+Win, and the letters Windows gives there. However its
/// keys are let go, it stops, and none stays down.
fn hold_to_talk(test: &TestCore, window: Window, failures: &mut Failures) {
    let given = given_with_the_hold(test);
    for letter in given.iter().copied() {
        let what = as_what(letter);
        for let_go in [[CTRL, WIN], [WIN, CTRL]] {
            let session = format!("hold to talk as {what}, {let_go:?} let go in turn");
            window.bring_to_front();
            let started = runs(test, || {
                down(CTRL);
                millis(20);
                down(WIN);
            });
            failures.check(
                started == ["Start { request: None, allow_auto_stop: false }"],
                &format!("{session} ran {started:?}"),
            );
            record(test, &session, false, |recording| {
                let works = recording.letters();
                failures.check(
                    works.note == given.contains(&Letter::Note)
                        && works.voice == given.contains(&Letter::Voice),
                    &format!("{session}: {works:?}"),
                );
                for now in [what, TEXT, what] {
                    tap(key_of(letter));
                    let line = format!("{session}: a tap makes it {now}");
                    failures.check(recording.becomes(now), &line);
                }
                let stopped = runs(test, || {
                    up(let_go[0]);
                    millis(150);
                    up(let_go[1]);
                });
                failures.check(stopped == ["Stop"], &format!("{session} ran {stopped:?}"));
                let end = recording.state();
                failures.check(end == what, &format!("{session}: it ended as {end}"));
            });
            millis(300);
            let mut stuck = EVERY_KEY.to_vec();
            stuck.retain(|key| is_down(*key));
            failures.check(stuck.is_empty(), &format!("{session}: {stuck:?} stuck"));
            failures.check(
                window.is_in_front(),
                &format!("{session}: the app lost the keyboard"),
            );
            let keys = arrived();
            failures.check(
                keys.is_empty(),
                &format!("{session}: {keys:x?} reached the app"),
            );
        }
    }
    window.bring_to_front();
    for key in [Q, A] {
        tap(key);
    }
    millis(100);
    let keys = arrived();
    failures.check(
        keys == [Q.virtual_key, A.virtual_key],
        &format!("after hold to talk: {keys:x?} reached the app"),
    );
}

/// Every check, on an engine whose hotkeys are set up.
fn check_all(test: &TestCore, window: Window) -> Failures {
    let mut failures = Failures::default();
    window.bring_to_front();
    tap(A);
    millis(100);
    // Or nothing below would prove that a letter was kept from it.
    assert_eq!(arrived(), [A.virtual_key], "the window gets the keyboard");
    plain_taps(test, &mut failures);
    toggle_key_holds(test, &mut failures);
    hold_to_talk(test, window, &mut failures);
    failures
}

#[test]
fn q_and_a_switch_a_recording_and_stay_the_apps_otherwise() {
    if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true") {
        return;
    }
    let _alone = KEYS_IN_A_TEST
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let _keys_up = KeysUp;

    let (ready, shown) = mpsc::channel();
    let window_thread = thread::spawn(move || run_window(&ready));
    let window = Window(shown.recv_timeout(Duration::from_secs(10)).expect("shown"));

    let (ready, runs) = mpsc::channel();
    let (ask, requests) = mpsc::channel::<Request>();
    let hotkeys_thread = thread::spawn(move || run_hotkeys(&ready, &requests));
    let thread_id = runs.recv_timeout(Duration::from_secs(10)).expect("runs");

    let test = TestCore::new();
    test.host.turn_voice(true);
    test.host.turn_letters_on();
    let core: &Core = &test.core;
    let on_real_keys = &core.backend().send_voice().test_on_real_keys;
    on_real_keys.store(true, Ordering::SeqCst);
    // Every shortcut Windows was asked for: its events carry only a number.
    let asked = Arc::new(Mutex::new(Vec::<HotKey>::new()));
    let asks = asked.clone();
    test.host.register_really(move |key, take| {
        asks.lock().unwrap().push(key);
        let (answer, answered) = mpsc::channel();
        ask.send((key, take, answer))
            .map_err(|error| error.to_string())?;
        // SAFETY: wakes a thread of this test.
        unsafe { PostThreadMessageW(thread_id, WM_APP, WPARAM(0), LPARAM(0)) }
            .map_err(|error| error.to_string())?;
        answered
            .recv_timeout(Duration::from_secs(5))
            .map_err(|error| error.to_string())?
    });

    let settings = HotkeySettings {
        hold_to_talk: "Ctrl+Win".into(),
        toggle_dictation: "Backquote".into(),
        toggle_dictation_trigger: TriggerEdge::Release,
        paste_last_transcript: "Ctrl+Alt+V".into(),
        open_dashboard: "Ctrl+Alt+D".into(),
        discard_dictation: "Ctrl+Alt+X".into(),
        ..Default::default()
    };
    let end = AtomicBool::new(false);
    let checked = thread::scope(|scope| {
        scope.spawn(|| {
            while !end.load(Ordering::SeqCst) {
                let events = GlobalHotKeyEvent::receiver();
                let Ok(event) = events.recv_timeout(Duration::from_millis(50)) else {
                    continue;
                };
                let known = asked.lock().unwrap().clone();
                if let Some(key) = known.iter().find(|key| key.id() == event.id) {
                    hotkeys::handle_shortcut(core, key, event);
                }
            }
        });
        // The threads must end even when a check fails.
        let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            hotkeys::setup(core, &settings, false).expect("the hotkeys");
            wait_for("the key events", crate::platform::hears_keys);
            check_all(&test, window)
        }));
        end.store(true, Ordering::SeqCst);
        checked
    });
    // The watchers end with a set registered in a copy without hotkeys.
    test.host.turn_hotkeys_off();
    hotkeys::replace_hotkeys(core, &settings, &settings).expect("the watchers end");
    test.core.shutdown();
    // SAFETY: asks a thread of this test, and its window, to end.
    unsafe {
        let _ = PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        let _ = PostMessageW(window.handle(), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    hotkeys_thread.join().expect("the hotkeys' thread");
    window_thread.join().expect("the window's thread");
    match checked {
        Ok(failures) => assert!(failures.0.is_empty(), "{:#?}", failures.0),
        Err(panic) => std::panic::resume_unwind(panic),
    }
}
